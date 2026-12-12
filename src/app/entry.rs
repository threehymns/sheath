use crate::vfs as fs;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const PREVIEW_LIMIT: u64 = 24 * 1024;

/// One id component escaped for a row id: `%`, `:`, `/` and `\` become `%XX`, so a name
/// carrying a colon (`a:b.txt`) can never collide with a search hit's folder-plus-name
/// (`a`/`b.txt`), and a literal `%3A` in a name cannot impersonate an escaped colon.
pub(super) fn escape_id_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%25"),
            ':' => out.push_str("%3A"),
            '/' => out.push_str("%2F"),
            '\\' => out.push_str("%5C"),
            other => out.push(other),
        }
    }
    out
}

/// A relative folder as the folder part of a search row's id: each component escaped, joined
/// with the `:` separator the id format uses between folder and name.
pub(super) fn escape_id_relative(relative: &str) -> String {
    // `/` separates components in archive relatives on every platform; a `\` only
    // separates in a Windows path (on Unix it is data a name can carry, and
    // `escape_id_component` escapes it as such).
    relative
        .split(|ch| ch == '/' || (cfg!(windows) && ch == '\\'))
        .map(escape_id_component)
        .collect::<Vec<_>>()
        .join(":")
}

/// The id of the row named `name`, in `relative` below the folder on screen when a search
/// reached it from there. The one construction every row id goes through: the folder and
/// the name are each escaped (`%XX` for `%`, `:`, `/` and `\`), so two different
/// (folder, name) pairs — `a:b` in the folder on screen against `b` in folder `a:` —
/// never build the same id, and a literal `%3A` in a name cannot impersonate an escaped
/// colon either.
pub(super) fn row_id(relative: Option<&str>, name: &str) -> String {
    match relative.filter(|relative| !relative.is_empty()) {
        Some(relative) => format!(
            "f:{}:{}",
            escape_id_relative(relative),
            escape_id_component(name)
        ),
        None => format!("f:{}", escape_id_component(name)),
    }
}

/// Whether `id` is a search row's id — a folder below the one on screen rides in it, marked
/// by a literal `:` separator after `f:` (a colon inside a folder component or a plain
/// name is escaped to `%3A`, so it never reads as that separator).
pub(super) fn is_search_id(id: &str) -> bool {
    id.strip_prefix("f:").is_some_and(|rest| rest.contains(':'))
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
        // `file_type` comes from the directory read itself on native builds, so it names a
        // link without a stat. A link's rows show its target's size, date and kind, so a
        // working link needs only the target's metadata — the one stat — where keeping the
        // link's own metadata first cost a second. A dangling link has no target to stat, so
        // it falls back to its own metadata, as a plain entry uses its only one.
        let mut link_meta = None;
        let is_symlink = match dir_entry.file_type() {
            Ok(file_type) => file_type.is_symlink(),
            Err(_) => {
                let meta = dir_entry.metadata().ok()?;
                let is_symlink = meta.file_type().is_symlink();
                link_meta = Some(meta);
                is_symlink
            }
        };
        if is_symlink {
            match fs::metadata(&path) {
                Ok(target) => Entry::build(path, name, true, target, false),
                Err(_) => {
                    let link = match link_meta {
                        Some(meta) => meta,
                        None => dir_entry.metadata().ok()?,
                    };
                    Entry::build(path, name, true, link, true)
                }
            }
        } else {
            let meta = match link_meta {
                Some(meta) => meta,
                None => dir_entry.metadata().ok()?,
            };
            Entry::build(path, name, false, meta, true)
        }
    }

    /// The row for a path a search found below the folder on screen. `relative` is the folder it
    /// was found in, empty for the folder's own entries.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn at(path: PathBuf, relative: Option<String>) -> Option<Entry> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        // A path-only caller has no `DirEntry` to read a free `file_type` from, so the
        // link's own metadata is the stat that names it: a plain entry needs no other, and
        // a link's rows show its target's fields, falling back to the link's own for a
        // dangling one.
        let link_meta = fs::symlink_metadata(&path).ok()?;
        let is_symlink = link_meta.file_type().is_symlink();
        let mut entry = if is_symlink {
            match fs::metadata(&path) {
                Ok(target) => Entry::build(path, name, true, target, false)?,
                Err(_) => Entry::build(path, name, true, link_meta, true)?,
            }
        } else {
            Entry::build(path, name, false, link_meta, true)?
        };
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

    /// The row from the one metadata the caller fetched: `meta` is the target's for a
    /// working link (`meta_is_link` false) and the entry's own otherwise, so the size,
    /// dates, kind and permissions are the target's for a link and its own for the rest,
    /// exactly as the two-stat read reported them.
    fn build(
        path: PathBuf,
        name: String,
        is_symlink: bool,
        meta: fs::Metadata,
        meta_is_link: bool,
    ) -> Option<Entry> {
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
        // A target that reports no date falls back to the link's own, fetched only then:
        // the common case stays at the one stat the caller already made. One lazy fetch
        // serves both dates, so a filesystem with no birth time costs a working link one
        // extra stat, not two.
        let modified = meta.modified().ok();
        let created = meta.created().ok();
        let (modified, created) = if !meta_is_link && (modified.is_none() || created.is_none()) {
            let (link_modified, link_created) = link_dates(&path);
            (modified.or(link_modified), created.or(link_created))
        } else {
            (modified, created)
        };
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
            modified,
            created,
            readonly: meta.permissions().readonly(),
            permissions: crate::format::permissions(&meta),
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
        let is_apk = !is_dir && is_apk(&path);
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
            is_apk,
            relative,
            size: if is_dir { 0 } else { size },
            modified,
            created: None,
            readonly: true,
            permissions: "Read-only".into(),
        }
    }

    pub fn hidden(&self) -> bool {
        // A search hit under a hidden folder is hidden itself, however plain its leaf
        // name reads: the folder part of its id (`relative`) carries the folders it was
        // found under, and any dot component among them hides the row.
        self.name.starts_with('.')
            || self.relative.as_deref().is_some_and(|relative| {
                relative
                    .split(['/', '\\'])
                    .any(|part| part.starts_with('.') && part != "." && part != "..")
            })
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }
}

// The link's own dates, for a target that reports none of its own. Only the
// fallback in `build` asks, and only on a platform that has links. One stat
// serves both: on a filesystem without birth times both dates fall back, and
// asking for each separately would stat the link twice.
#[cfg(not(target_arch = "wasm32"))]
fn link_dates(path: &Path) -> (Option<SystemTime>, Option<SystemTime>) {
    match fs::symlink_metadata(path) {
        Ok(meta) => (meta.modified().ok(), meta.created().ok()),
        Err(_) => (None, None),
    }
}

#[cfg(target_arch = "wasm32")]
fn link_dates(_path: &Path) -> (Option<SystemTime>, Option<SystemTime>) {
    (None, None)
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
pub(super) fn is_apk(path: &Path) -> bool {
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

/// The preview a file's bytes make: text when they decode, otherwise a binary note. The full
/// text is returned; the callers bound what they read (`PREVIEW_LIMIT`), and the pane is the
/// one that shows only a first slice of it.
pub(super) fn preview_bytes(bytes: &[u8]) -> Preview {
    if let Some(text) = utf16_bom_text(bytes) {
        return Preview::Text(text);
    }
    if bytes.contains(&0) {
        return Preview::Binary;
    }
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => Preview::Text(text),
        Err(_) => Preview::Binary,
    }
}

/// A UTF-16LE or BE text with a byte-order mark, decoded. Without a BOM these bytes are
/// indistinguishable from binary, so only a marked file is read this way. An unpaired surrogate
/// and a dangling odd byte each become one replacement character, the lossy reading a partly
/// broken UTF-16 file still deserves instead of no preview at all. A UTF-32 BOM is not this.
fn utf16_bom_text(bytes: &[u8]) -> Option<String> {
    let little = if bytes.starts_with(&[0xFF, 0xFE]) {
        if bytes.starts_with(&[0xFF, 0xFE, 0, 0]) {
            return None;
        }
        true
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        false
    } else {
        return None;
    };
    let rest = &bytes[2..];
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    let mut text = String::from_utf16_lossy(&units);
    if rest.len() % 2 == 1 {
        text.push('\u{fffd}');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        let mut bytes = if little {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            let pair = if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    }

    #[test]
    fn utf16le_with_a_bom_previews_as_text_not_binary() {
        let bytes = utf16("héllo preview\n", true);
        assert!(bytes.contains(&0), "UTF-16 ASCII is full of NUL bytes");
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "héllo preview\n"));
    }

    #[test]
    fn utf16be_with_a_bom_previews_as_text_not_binary() {
        let bytes = utf16("héllo preview\n", false);
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "héllo preview\n"));
    }

    #[test]
    fn a_dangling_odd_byte_in_utf16_becomes_a_replacement_character() {
        let mut bytes = utf16("hi", true);
        bytes.push(0x41);
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "hi\u{fffd}"));
    }

    #[test]
    fn id_components_escape_the_separator_and_the_escape_character() {
        assert_eq!(escape_id_component("a:b.txt"), "a%3Ab.txt");
        assert_eq!(escape_id_component("a%3Ab"), "a%253Ab");
        assert_eq!(escape_id_component("a/b\\c"), "a%2Fb%5Cc");
        assert_eq!(escape_id_component("plain.txt"), "plain.txt");
        assert_eq!(escape_id_relative("a:b/c"), "a%3Ab:c");
        assert_eq!(escape_id_relative("src/deep"), "src:deep");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_row_shows_its_targets_fields_and_a_dangling_link_still_lists() {
        let dir = std::env::temp_dir().join(format!("sheath-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("real.txt"), "12345").unwrap();
        std::os::unix::fs::symlink("real.txt", dir.join("filelink")).unwrap();
        std::os::unix::fs::symlink("folder", dir.join("dirlink")).unwrap();
        std::os::unix::fs::symlink("nowhere", dir.join("deadlink")).unwrap();
        let rows: std::collections::HashMap<String, Entry> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|item| Entry::read(&item))
            .map(|entry| (entry.name.clone(), entry))
            .collect();
        let filelink = &rows["filelink"];
        assert!(filelink.is_symlink && !filelink.is_dir);
        assert_eq!(filelink.size, 5);
        let dirlink = &rows["dirlink"];
        assert!(dirlink.is_symlink && dirlink.is_dir);
        let deadlink = &rows["deadlink"];
        assert!(deadlink.is_symlink && !deadlink.is_dir);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_colon_in_a_root_name_never_collides_with_a_hit_below() {
        let dir = std::env::temp_dir().join(format!("sheath-colon-{}", std::process::id()));
        let sub = dir.join("a");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("a:b.txt"), "root").unwrap();
        std::fs::write(sub.join("b.txt"), "below").unwrap();
        let root = Entry::at(dir.join("a:b.txt"), None).expect("the root row");
        let below = Entry::at(sub.join("b.txt"), Some("a".to_owned())).expect("the hit below");
        // '%' itself escapes, so a name that spells an escape cannot impersonate one either.
        let percent = Entry::archived(
            dir.join("a%3Ab.txt"),
            "a%3Ab.txt".into(),
            false,
            1,
            None,
            None,
        );
        assert_ne!(root.id, below.id, "{} vs {}", root.id, below.id);
        assert_ne!(percent.id, root.id);
        assert_ne!(percent.id, below.id);
        let archived_below = Entry::archived(
            dir.join("a").join("b.txt"),
            "b.txt".into(),
            false,
            1,
            None,
            Some("a".into()),
        );
        assert_eq!(archived_below.id, below.id);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn plain_text_and_binary_are_unchanged() {
        assert!(matches!(preview_bytes(b"hello\n"), Preview::Text(text) if text == "hello\n"));
        assert!(matches!(preview_bytes(b"a\0b"), Preview::Binary));
        assert!(matches!(
            preview_bytes(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]),
            Preview::Binary
        ));
    }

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
        assert!(!is_search_id("f:a%3Ab"));
        assert!(!is_search_id("other"));
    }
}
