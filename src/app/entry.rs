use crate::vfs as fs;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const PREVIEW_LIMIT: u64 = 24 * 1024;

/// Escapes one part of a row id: `/` becomes the `:` separator, and a literal `:` or `\`
/// in a name is backslash-escaped, so two different (folder, name) pairs — `a:b` in the
/// folder on screen against `b` in folder `a:` — never build the same id.
fn escape_id_part(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '/' => out.push(':'),
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            other => out.push(other),
        }
    }
}

/// The id of the row named `name`, in `relative` below the folder on screen when a search
/// reached it from there. The one construction every row id goes through.
pub(super) fn row_id(relative: Option<&str>, name: &str) -> String {
    let mut id = String::from("f:");
    if let Some(relative) = relative.filter(|relative| !relative.is_empty()) {
        escape_id_part(relative, &mut id);
        id.push(':');
    }
    escape_id_part(name, &mut id);
    id
}

/// Whether `id` is a search row's id — a folder below the one on screen rides in it, marked
/// by an unescaped `:` separator after `f:` (a colon in a plain name is escaped).
pub(super) fn is_search_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("f:") else {
        return false;
    };
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            ':' => return true,
            _ => {}
        }
    }
    false
}

pub struct Entry {
    pub id: String,
    // The row's name element key, built once so a scrolling frame need not format it.
    pub name_key: String,
    pub name: String,
    pub path: PathBuf,
    // Read once, so sorting and the Kind column need no per-frame work.
    kind: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    // Whether the name says the file is a picture, so the rows can ask for a thumbnail while
    // the kind and size already came from the target's metadata.
    pub is_image: bool,
    // Whether the name says the file is an APK, whose launcher icon stands in as its thumbnail.
    pub is_apk: bool,
    // The folder this row was found in, below the one on screen, when a search reached it.
    pub relative: Option<String>,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub readonly: bool,
    pub permissions: String,
}

impl Entry {
    pub(super) fn read(dir_entry: &fs::DirEntry) -> Option<Entry> {
        let path = dir_entry.path();
        let name = dir_entry.file_name().to_string_lossy().into_owned();
        // `DirEntry::metadata` reports the link itself, so a symlink's size and kind come from
        // its target.
        Entry::build(path, name, dir_entry.metadata().ok()?)
    }

    /// The row for a path a search found below the folder on screen. `relative` is the folder it
    /// was found in, empty for the folder's own entries.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn at(path: PathBuf, relative: Option<String>) -> Option<Entry> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let link_meta = fs::symlink_metadata(&path).ok()?;
        let mut entry = Entry::build(path, name, link_meta)?;
        if let Some(relative) = relative {
            // A name is only unique within its own folder, so a match from below carries the
            // folder it was found in. Without it two `notes.txt` rows would share one id, and
            // every action that resolves a row by id would take the first of them. Slashes
            // become colons, which keeps the id clear of the `/`-separated key paths Rune uses.
            entry.id = row_id(Some(&relative), &entry.name);
            entry.name_key = format!("name-{}", entry.id);
            entry.relative = Some(relative);
        }
        Some(entry)
    }

    fn build(path: PathBuf, name: String, link_meta: fs::Metadata) -> Option<Entry> {
        let is_symlink = link_meta.file_type().is_symlink();
        let target_meta = if is_symlink {
            fs::metadata(&path).ok()
        } else {
            None
        };
        let meta = target_meta.as_ref().unwrap_or(&link_meta);
        let is_dir = meta.is_dir();
        // The id's `:` separators keep it clear of the `/`-separated key paths Rune uses.
        let id = row_id(None, &name);
        let kind = crate::format::kind(&name, is_dir, is_symlink);
        let is_image = !is_dir && is_image(&path);
        // A shared folder's APK is not unzipped by the browser that decodes its pictures.
        #[cfg(not(target_arch = "wasm32"))]
        let is_apk = !is_dir && is_apk(&path);
        #[cfg(target_arch = "wasm32")]
        let is_apk = false;
        Some(Entry {
            name_key: format!("name-{id}"),
            id,
            name,
            path,
            kind,
            is_dir,
            is_symlink,
            is_image,
            is_apk,
            relative: None,
            size: if is_dir { 0 } else { meta.len() },
            modified: meta.modified().or_else(|_| link_meta.modified()).ok(),
            created: meta.created().or_else(|_| link_meta.created()).ok(),
            readonly: meta.permissions().readonly(),
            permissions: crate::format::permissions(meta),
        })
    }

    /// The row for an item inside an archive. The path runs through the archive file, so it
    /// names the entry to a person but no filesystem call can follow it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn archived(
        path: PathBuf,
        name: String,
        is_dir: bool,
        size: u64,
        modified: Option<SystemTime>,
        relative: Option<String>,
    ) -> Entry {
        let kind = crate::format::kind(&name, is_dir, false);
        let is_image = !is_dir && is_image(&path);
        // A search hit from below carries its folder in its id, as Entry::at does on disk: a
        // name is only unique within its own folder.
        let id = row_id(relative.as_deref(), &name);
        Entry {
            name_key: format!("name-{id}"),
            id,
            name,
            path,
            kind,
            is_dir,
            is_symlink: false,
            is_image,
            is_apk: false,
            relative,
            size: if is_dir { 0 } else { size },
            modified,
            created: None,
            readonly: true,
            permissions: "Read-only".into(),
        }
    }

    pub fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }
}

pub enum Preview {
    Text(String),
    Image,
    /// A file whose text preview is being read on a worker.
    Reading,
    /// A folder, with its number of entries once it has been counted. A folder on disk is
    /// counted on a worker, so the pane reads "Counting…" until the count lands.
    Folder(Option<usize>),
    TooLarge,
    Binary,
}

impl Preview {
    /// Whether this is a placeholder for a read still on a worker, rather than an answer.
    pub(super) fn pending(&self) -> bool {
        matches!(self, Preview::Reading | Preview::Folder(None))
    }
}

#[cfg(test)]
impl Entry {
    /// A row for tests that exercise the Listing without a filesystem.
    pub(crate) fn fixture(name: &str, is_dir: bool) -> Entry {
        let id = row_id(None, name);
        Entry {
            name_key: format!("name-{id}"),
            id,
            name: name.to_owned(),
            path: PathBuf::from(name),
            kind: if is_dir {
                "Folder".into()
            } else {
                "Text document".into()
            },
            is_dir,
            is_symlink: false,
            is_image: false,
            is_apk: false,
            relative: None,
            size: if is_dir { 0 } else { 1 },
            modified: None,
            created: None,
            readonly: false,
            permissions: String::new(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_apk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
}

pub(super) fn is_image(path: &Path) -> bool {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        extension.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tif"
            | "tiff"
            | "svg"
            | "svgz"
            | "avif"
            | "heic"
            | "heif"
            | "ico"
    )
}

pub(super) fn compare_time(a: Option<SystemTime>, b: Option<SystemTime>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The text preview of a file, read on a worker. A picture never reaches here: the row answers
/// [`Preview::Image`] and its bytes are decoded elsewhere.
pub(super) fn read_preview(path: &Path) -> Option<Preview> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > PREVIEW_LIMIT {
        return Some(Preview::TooLarge);
    }
    let bytes = fs::read(path).ok()?;
    Some(preview_bytes(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_paths_never_share_a_row_id() {
        // A colon in a folder or a name is data, not the separator: these pairs spelled
        // the same id before the escape.
        assert_ne!(row_id(Some("a"), "b:c"), row_id(Some("a:b"), "c"));
        assert_ne!(row_id(None, "a:b"), row_id(Some("a"), "b"));
        assert_eq!(row_id(Some("src/deep"), "notes.md"), "f:src:deep:notes.md");
        assert_eq!(row_id(None, "notes.md"), "f:notes.md");
    }

    #[test]
    fn only_folder_carrying_ids_read_as_search_ids() {
        assert!(is_search_id("f:src:deep:notes.md"));
        assert!(!is_search_id("f:notes.md"));
        assert!(!is_search_id(r"f:a\:b"));
        assert!(!is_search_id("other"));
    }
}

/// The preview a file's bytes make: text when they decode, otherwise a binary note.
pub(super) fn preview_bytes(bytes: &[u8]) -> Preview {
    if bytes.contains(&0) {
        return Preview::Binary;
    }
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => Preview::Text(text),
        Err(_) => Preview::Binary,
    }
}
