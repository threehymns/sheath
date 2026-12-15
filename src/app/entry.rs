use crate::vfs as fs;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

mod links;
mod preview;

pub use preview::Preview;
pub(super) use preview::{preview_bytes, read_preview};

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

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    // Read once, so sorting and the Kind column need no per-frame work.
    kind: Cow<'static, str>,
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
    pub mode: Option<u32>,
    // Whether the metadata behind this row is a link's own (a dangling link whose target
    // could not be statted), so the inspector's permission string keeps its `l` first
    // character only there, as it did when the string was built from that metadata.
    pub meta_symlink: bool,
}

impl Entry {
    pub(crate) fn read(dir_entry: &fs::DirEntry) -> Option<Entry> {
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
        let kind = crate::format::kind_cow(&name, is_dir, is_symlink);
        let is_image = !is_dir && is_image(&path);
        // A shared folder's APK is not unzipped by the browser that decodes its pictures.
        #[cfg(not(target_arch = "wasm32"))]
        let is_apk = !is_dir && is_apk(&path);
        #[cfg(target_arch = "wasm32")]
        let is_apk = false;
        // A target that reports no modified date falls back to the link's own, fetched
        // only then: the common case stays at the one stat the caller already made, and
        // one lazy fetch serves both dates when it runs. A missing created date alone
        // costs no stat here; the inspector asks for the link's own when it shows one.
        let modified = meta.modified().ok();
        let created = meta.created().ok();
        let (modified, created) = if !meta_is_link && modified.is_none() {
            let (link_modified, link_created) = links::link_dates(&path);
            (modified.or(link_modified), created.or(link_created))
        } else {
            (modified, created)
        };
        // The raw mode rides along for the inspector to format on demand; only a Unix
        // metadata carries one, and only there does the permission string read from it.
        #[cfg(unix)]
        let (mode, meta_symlink) = {
            use std::os::unix::fs::PermissionsExt;
            (
                Some(meta.permissions().mode()),
                meta.file_type().is_symlink(),
            )
        };
        #[cfg(not(unix))]
        let (mode, meta_symlink) = (None, false);
        Some(Entry {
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
            mode,
            meta_symlink,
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
        let kind = crate::format::kind_cow(&name, is_dir, false);
        let is_image = !is_dir && is_image(&path);
        let is_apk = !is_dir && is_apk(&path);
        // A search hit from below carries its folder in its id, as Entry::at does on disk: a
        // name is only unique within its own folder.
        let id = row_id(relative.as_deref(), &name);
        Entry {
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
            mode: None,
            meta_symlink: false,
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

    /// The kind label as a `Cow`, for the worker sort's snapshot: cloning it is free for
    /// every known kind and copies only an unknown extension's uppercased label.
    pub(crate) fn kind_cow(&self) -> Cow<'static, str> {
        self.kind.clone()
    }

    /// The created date to show: the stored one, or — for a link whose target reported
    /// none and whose row therefore stored `None` — the link's own, fetched now. Only the
    /// inspector asks, so a folder of links pays no stat for a date nobody displayed.
    pub(crate) fn display_created(&self) -> Option<SystemTime> {
        self.created.or_else(|| {
            if self.is_symlink {
                links::link_dates(&self.path).1
            } else {
                None
            }
        })
    }
}

#[cfg(test)]
impl Entry {
    /// A row for tests that exercise the Listing without a filesystem.
    pub(crate) fn fixture(name: &str, is_dir: bool) -> Entry {
        let id = row_id(None, name);
        Entry {
            id,
            name: name.to_owned(),
            path: PathBuf::from(name),
            kind: if is_dir {
                Cow::Borrowed("Folder")
            } else {
                Cow::Borrowed("Text document")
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
            mode: None,
            meta_symlink: false,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_apk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
}

pub(super) fn is_image(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("png")
            || extension.eq_ignore_ascii_case("jpg")
            || extension.eq_ignore_ascii_case("jpeg")
            || extension.eq_ignore_ascii_case("gif")
            || extension.eq_ignore_ascii_case("webp")
            || extension.eq_ignore_ascii_case("bmp")
            || extension.eq_ignore_ascii_case("tif")
            || extension.eq_ignore_ascii_case("tiff")
            || extension.eq_ignore_ascii_case("svg")
            || extension.eq_ignore_ascii_case("svgz")
            || extension.eq_ignore_ascii_case("avif")
            || extension.eq_ignore_ascii_case("heic")
            || extension.eq_ignore_ascii_case("heif")
            || extension.eq_ignore_ascii_case("ico")
    })
}

pub(super) fn compare_time(a: Option<SystemTime>, b: Option<SystemTime>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
