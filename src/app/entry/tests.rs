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
    assert!(
        matches!(preview_bytes(b"plain \xff\xfe bytes"), Preview::Binary),
        "invalid UTF-8 without a NUL byte is still binary"
    );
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

#[test]
fn permission_text_matches_the_metadata_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "hi").unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    let entry = Entry::at(file, None).unwrap();
    assert_eq!(entry.permissions(), crate::format::permissions(&meta));
}

#[cfg(unix)]
#[test]
fn permission_text_matches_old_output_for_files_folders_and_links() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "hi").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o750)).unwrap();
    std::os::unix::fs::symlink("notes.txt", dir.path().join("link")).unwrap();
    std::os::unix::fs::symlink("nowhere", dir.path().join("dead")).unwrap();

    for name in ["notes.txt", "folder", "link", "dead"] {
        let path = dir.path().join(name);
        let meta = std::fs::metadata(&path)
            .or_else(|_| std::fs::symlink_metadata(&path))
            .unwrap();
        let entry = Entry::at(path, None).unwrap();
        assert_eq!(
            entry.permissions(),
            crate::format::permissions(&meta),
            "{name}"
        );
    }
    assert_eq!(
        Entry::at(dir.path().join("notes.txt"), None)
            .unwrap()
            .permissions(),
        "-rw-r----- · 640"
    );
    assert_eq!(
        Entry::at(dir.path().join("folder"), None)
            .unwrap()
            .permissions(),
        "drwxr-x--- · 750"
    );
    assert_eq!(
        Entry::at(dir.path().join("link"), None)
            .unwrap()
            .permissions(),
        "-rw-r----- · 640"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn archived_entries_read_as_read_only() {
    let entry = Entry::archived(
        PathBuf::from("bundle.zip/notes.txt"),
        "notes.txt".into(),
        false,
        1,
        None,
        None,
    );
    assert_eq!(entry.permissions(), "Read-only");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn image_detection_ignores_extension_case() {
    for name in [
        "photo.PNG",
        "photo.Jpg",
        "photo.JPEG",
        "photo.GiF",
        "photo.WEBP",
        "photo.BMP",
        "photo.TIF",
        "photo.TIFF",
        "photo.SVG",
        "photo.SVGZ",
        "photo.AVIF",
        "photo.HEIC",
        "photo.HEIF",
        "photo.ICO",
    ] {
        let entry = Entry::archived(
            PathBuf::from(format!("bundle.zip/{name}")),
            name.into(),
            false,
            1,
            None,
            None,
        );
        assert!(entry.is_image, "{name} is a picture");
    }
    for name in ["photo.txt", "photo.pngx", "photo"] {
        let entry = Entry::archived(
            PathBuf::from(format!("bundle.zip/{name}")),
            name.into(),
            false,
            1,
            None,
            None,
        );
        assert!(!entry.is_image, "{name} is not a picture");
    }
}

#[test]
fn a_preview_past_the_limit_is_too_large_and_one_at_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let at_limit = dir.path().join("at-limit.txt");
    std::fs::write(&at_limit, vec![b'a'; PREVIEW_LIMIT as usize]).unwrap();
    assert!(matches!(read_preview(&at_limit), Some(Preview::Text(_))));
    let past_limit = dir.path().join("past-limit.txt");
    std::fs::write(&past_limit, vec![b'a'; PREVIEW_LIMIT as usize + 1]).unwrap();
    assert!(matches!(read_preview(&past_limit), Some(Preview::TooLarge)));
}

#[test]
fn a_preview_refuses_a_non_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_preview(dir.path()).is_none(), "a folder is not a file");
    #[cfg(unix)]
    if std::path::Path::new("/dev/zero").exists() {
        assert!(
            read_preview(std::path::Path::new("/dev/zero")).is_none(),
            "a character device is not read"
        );
    }
}

#[test]
fn a_backslash_in_a_unix_folder_name_does_not_hide_a_search_hit() {
    let mut entry = Entry::fixture("notes.txt", false);
    entry.relative = Some("plain\\.hidden".to_owned());
    if cfg!(windows) {
        assert!(
            entry.hidden(),
            "a backslash separates components on Windows"
        );
    } else {
        assert!(
            !entry.hidden(),
            "on Unix the backslash is part of the folder name, which is not hidden"
        );
    }
    let mut hidden = Entry::fixture("notes.txt", false);
    hidden.relative = Some("plain/.hidden".to_owned());
    assert!(
        hidden.hidden(),
        "a slash-separated hidden folder still hides"
    );
}
