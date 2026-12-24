use super::helpers::*;
use crate::app::Preview;
use crate::keybinds::Action;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tempfile::TempDir;

fn zip_with(dir: &TempDir, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.path().join(name);
    let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (inner, body) in files {
        writer
            .start_file(*inner, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap();
    path
}

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
    let image = RgbaImage::from_pixel(width, height, Rgba(color));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

/// An APK package (a ZIP of launcher icons) held in memory, to nest inside an archive.
fn apk_bytes() -> Vec<u8> {
    let small = png_bytes(16, 16, [200, 40, 40, 255]);
    let large = png_bytes(96, 96, [40, 90, 200, 255]);
    let mut package = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, picture) in [
        ("res/mipmap-mdpi/ic_launcher.png", &small),
        ("res/mipmap-xxxhdpi/ic_launcher.png", &large),
    ] {
        package.start_file(name, options).unwrap();
        package.write_all(picture).unwrap();
    }
    package.finish().unwrap().into_inner()
}

fn gzipped(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn tar_gz_with(dir: &TempDir, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.path().join(name);
    let file = fs::File::create(&path).unwrap();
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(gz);
    for (inner, body) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, *inner, *body).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap();
    path
}

fn tar_with(dir: &TempDir, name: &str, make: impl FnOnce(&mut tar::Builder<fs::File>)) -> PathBuf {
    let path = dir.path().join(name);
    let mut builder = tar::Builder::new(fs::File::create(&path).unwrap());
    make(&mut builder);
    builder.finish().unwrap();
    path
}

fn tar_header(
    mode: u32,
    mtime: u64,
    size: u64,
    ty: tar::EntryType,
    link: Option<&str>,
) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_mode(mode);
    header.set_mtime(mtime);
    header.set_size(size);
    header.set_entry_type(ty);
    if let Some(link) = link {
        header.set_link_name(link).unwrap();
    }
    header.set_cksum();
    header
}

fn extract_to(app: &mut crate::app::App, out: &std::path::Path) {
    app.begin_extract();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(out.display().to_string());
    app.submit_sheet(&mut rune::Tx::default());
}

#[test]
fn searching_an_archive_reaches_below_the_folder_on_screen() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("readme.txt", b"hello\n"),
            ("src/main.rs", b"fn main() {}\n"),
            ("src/deep/notes.md", b"# deep\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);

    app.search.text = "notes".into();
    app.apply_filter();
    let rows: Vec<(&str, Option<&str>, &str)> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| {
            (
                entry.name.as_str(),
                entry.relative.as_deref(),
                entry.id.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![("notes.md", Some("src/deep"), "f:src:deep:notes.md")],
        "the deep match is listed with the folder it is in: {rows:?}"
    );

    app.search.clear();
    app.apply_filter();
    assert_eq!(
        names(&app),
        ["src", "readme.txt"],
        "clearing the search puts the archive's own rows back"
    );
}

#[test]
fn extracting_a_file_and_a_folder_writes_them_beside_the_archive() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("readme.txt", b"hello\n"),
            ("src/main.rs", b"fn main() {}\n"),
            ("src/deep/notes.md", b"# deep\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:readme.txt");
    app.listing.toggle("f:src");
    app.sync_focus();
    app.begin_extract();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(out.display().to_string());
    app.submit_sheet(&mut rune::Tx::default());

    assert!(app.sheet.is_none(), "the sheet closes");
    assert_eq!(
        fs::read_to_string(out.join("readme.txt")).unwrap(),
        "hello\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("src").join("main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("src").join("deep").join("notes.md")).unwrap(),
        "# deep\n",
        "a folder extracts with everything below it"
    );
    assert!(app.in_archive(), "the archive is untouched and still open");
}

#[test]
fn extracting_onto_a_taken_name_numbers_the_arrival() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("readme.txt", b"hello\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    fs::write(dir.path().join("readme.txt"), "already here").unwrap();

    app.select_id("f:readme.txt");
    app.begin_extract();
    // The sheet opens on the folder beside the archive, where the name is taken.
    app.submit_sheet(&mut rune::Tx::default());

    assert!(app.sheet.is_none(), "the sheet closes");
    assert_eq!(
        fs::read_to_string(dir.path().join("readme.txt")).unwrap(),
        "already here"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("readme copy.txt")).unwrap(),
        "hello\n"
    );
}

#[test]
fn an_archives_row_menu_disables_what_would_change_it() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("readme.txt", b"hello\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    right_click(&mut rt, "f:readme.txt");
    assert!(rt.state.menu.is_some(), "the menu still opens");
    // Rename is the third item; in an archive it is disabled, so picking it does nothing —
    // no sheet, and above all no read-only error after the fact.
    click(&mut rt, "row-menu-item3");
    rt.frame(0.1);
    assert!(rt.state.sheet.is_none(), "no rename sheet opens");
    assert!(
        rt.state.error.is_none(),
        "nothing was offered and refused at the click: {:?}",
        rt.state.error
    );
}

#[test]
fn a_zip_opens_as_a_folder_and_navigates_like_one() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("readme.txt", b"hello\n"),
            ("src/main.rs", b"fn main() {}\n"),
            ("src/deep/notes.md", b"# deep\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);

    assert!(app.in_archive());
    assert_eq!(names(&app), ["src", "readme.txt"]);

    app.open_id("f:src");
    assert_eq!(names(&app), ["deep", "main.rs"]);
    app.open_id("f:deep");
    assert_eq!(names(&app), ["notes.md"]);

    app.up();
    assert_eq!(names(&app), ["deep", "main.rs"]);
    app.up();
    assert_eq!(names(&app), ["src", "readme.txt"]);
    app.up();
    assert!(!app.in_archive(), "Up at the archive's root leaves it");
    // The folder around the archive is read on the pool, and the row chosen with it lands
    // once that read does.
    app.settle_scan();
    assert_eq!(
        app.listing.focused(),
        Some("f:bundle.zip"),
        "the archive's own row is chosen in the folder around it"
    );
}

#[test]
fn back_and_forward_walk_into_and_out_of_an_archive() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("src/main.rs", b"fn main() {}\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    app.open_id("f:src");

    app.back();
    assert_eq!(names(&app), ["src"]);
    app.back();
    assert!(!app.in_archive(), "Back leaves the archive too");
    app.forward();
    assert!(app.in_archive(), "and Forward opens it again");
    assert_eq!(names(&app), ["src"]);
}

#[test]
fn a_tar_gz_lists_its_folders_and_previews_a_file() {
    let dir = fixture();
    let archive = tar_gz_with(
        &dir,
        "docs.tar.gz",
        &[
            ("docs/guide.md", b"# Guide\n"),
            ("docs/more/info.txt", b"more\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);

    assert_eq!(names(&app), ["docs"]);
    app.open_id("f:docs");
    assert_eq!(names(&app), ["more", "guide.md"]);

    app.select_id("f:guide.md");
    assert!(
        matches!(app.preview, Some(Preview::Reading)),
        "an archived text entry is read on a worker, not on the frame that selected it"
    );
    app.settle_read();
    let Some(Preview::Text(body)) = &app.preview else {
        panic!("expected a text preview from the archive");
    };
    assert!(body.contains("# Guide"));
    app.select_id("f:more");
    assert!(matches!(app.preview, Some(Preview::Folder(Some(1)))));
}

#[test]
fn a_picture_inside_an_archive_previews_from_its_bytes() {
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

    let picture = RgbaImage::from_pixel(64, 48, Rgba([10, 20, 30, 255]));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(picture.as_raw(), 64, 48, ExtendedColorType::Rgba8)
        .unwrap();

    let dir = fixture();
    let archive = zip_with(&dir, "pictures.zip", &[("photo.png", &png)]);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.open_archive(archive);
    app.select_id("f:photo.png");

    assert!(matches!(app.preview, Some(Preview::Image)));
    app.settle_preview();
    assert!(app.preview_error.is_none(), "{:?}", app.preview_error);
    let image = app.preview_image.as_ref().expect("the picture decoded");
    assert_eq!(image.size(), Some([64, 48]));
}

#[test]
fn a_picture_inside_a_tar_gz_previews_from_its_bytes() {
    let png = png_bytes(64, 48, [10, 20, 30, 255]);
    let dir = fixture();
    let archive = tar_gz_with(&dir, "pictures.tar.gz", &[("photo.png", &png)]);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.open_archive(archive);
    app.select_id("f:photo.png");

    assert!(matches!(app.preview, Some(Preview::Image)));
    app.settle_preview();
    assert!(app.preview_error.is_none(), "{:?}", app.preview_error);
    let image = app.preview_image.as_ref().expect("the picture decoded");
    assert_eq!(image.size(), Some([64, 48]));
}

#[test]
fn an_apk_inside_an_archive_previews_as_a_picture() {
    let apk = apk_bytes();
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("app.apk", &apk)]);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.open_archive(archive);
    let entry = app
        .listing
        .find("f:app.apk")
        .expect("the package is listed");
    assert!(entry.is_apk, "the archived entry knows it is an APK");

    app.select_id("f:app.apk");
    assert!(
        matches!(app.preview, Some(Preview::Image)),
        "an archived APK previews as a picture"
    );
    app.settle_preview();
    assert!(app.preview_error.is_none(), "{:?}", app.preview_error);
    let image = app
        .preview_image
        .as_ref()
        .expect("the launcher icon decoded");
    assert_eq!(image.size(), Some([96, 96]), "the densest launcher icon");
}

#[test]
fn an_svgz_inside_an_archive_previews_as_a_picture() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 48" width="64" height="48"><rect width="64" height="48" fill="#336699"/></svg>"##;
    let gz = gzipped(svg.as_bytes());
    assert!(
        gz.starts_with(&[0x1F, 0x8B]),
        "the fixture really is gzipped"
    );

    let dir = fixture();
    let archive = zip_with(
        &dir,
        "drawings.zip",
        &[("icon.svgz", &gz), ("gzipped.svg", &gz)],
    );
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.open_archive(archive);

    for name in ["icon.svgz", "gzipped.svg"] {
        app.select_id(&format!("f:{name}"));
        assert!(
            matches!(app.preview, Some(Preview::Image)),
            "{name} previews as a picture"
        );
        app.settle_preview();
        assert!(
            app.preview_error.is_none(),
            "{name}: {:?}",
            app.preview_error
        );
        let image = app
            .preview_image
            .as_ref()
            .unwrap_or_else(|| panic!("{name} decoded"));
        assert!(image.is_ready(), "{name} is ready to draw");
    }
}

#[test]
fn a_utf16le_bom_text_inside_an_archive_previews_as_text() {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in "héllo preview\n".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let dir = fixture();
    let archive = zip_with(&dir, "docs.zip", &[("notes.txt", &bytes)]);
    let mut app = app(&dir);
    app.open_archive(archive);

    app.select_id("f:notes.txt");
    assert!(
        matches!(app.preview, Some(Preview::Reading)),
        "the archived entry is read on a worker first"
    );
    app.settle_read();
    assert!(
        matches!(&app.preview, Some(Preview::Text(text)) if text == "héllo preview\n"),
        "UTF-16LE with a BOM is text, not binary"
    );
}

#[test]
fn an_archived_entry_past_the_preview_limit_is_too_large_on_the_worker() {
    let dir = fixture();
    let big = vec![b'a'; 30_000];
    let archive = zip_with(&dir, "big.zip", &[("big.txt", &big)]);
    let mut app = app(&dir);
    app.open_archive(archive);

    app.select_id("f:big.txt");
    assert!(matches!(app.preview, Some(Preview::Reading)));
    app.settle_read();
    assert!(
        matches!(app.preview, Some(Preview::TooLarge)),
        "past the 24 KiB preview limit the entry is refused, as a file on disk is"
    );
}

#[test]
fn the_where_row_of_an_archived_entry_names_the_archive_itself() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("src/deep/notes.md", b"# deep\n")]);
    let archive_path = dir.path().join("bundle.zip");
    let mut app = app(&dir);
    app.open_archive(archive);
    app.open_id("f:src");
    app.open_id("f:deep");
    app.select_id("f:notes.md");
    app.settle_read();

    let mut rt = runtime(app);
    rt.frame(0.0);
    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| text == &archive_path.display().to_string()),
        "the Where row shows the archive file itself: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == &format!("{}/src/deep", archive_path.display())),
        "no row shows the fabricated path through the archive: {texts:?}"
    );
}

#[test]
fn an_archive_is_read_only_and_its_folder_size_is_counted() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("readme.txt", b"hello\n"),
            ("src/main.rs", b"fn main() {}\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);
    app.select_id("f:readme.txt");

    assert!(!app.action_enabled(Action::Rename));
    assert!(!app.action_enabled(Action::Delete));
    assert!(!app.action_enabled(Action::NewFolder));
    assert!(!app.action_enabled(Action::Paste));
    assert!(
        app.action_enabled(Action::CopyPath),
        "reading where a row lives is still allowed"
    );
    assert!(
        !dir.path().join("readme.txt").exists(),
        "nothing was written"
    );

    app.select_id("f:src");
    app.calculate_folder_size();
    assert_eq!(
        app.folder_size,
        Some((13, 1)),
        "the archive's own entries answer the folder's size"
    );
}

#[test]
fn the_path_bar_names_the_archive_and_the_folder_inside_it() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("src/deep/notes.md", b"# deep\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    app.open_id("f:src");

    let crumbs: Vec<String> = app.crumbs().into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        crumbs.last().map(String::as_str),
        Some("src"),
        "the folder inside the archive is the last crumb: {crumbs:?}"
    );
    assert!(
        crumbs.contains(&"bundle.zip".to_owned()),
        "the archive itself is a crumb: {crumbs:?}"
    );
    assert_eq!(
        app.location_label(),
        format!("{}/src", app.cwd.join("bundle.zip").display()),
        "the label a screen reader hears names the archive too"
    );
}

#[test]
fn a_duplicate_member_fails_the_open_instead_of_hiding_the_second() {
    let dir = fixture();
    // The zip writer refuses a repeated name, so write a same-length stand-in and rename its
    // member in place: the local and central headers both carry the name.
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[("readme.txt", b"one\n"), ("readmf.txt", b"two\n")],
    );
    let mut bytes = fs::read(&archive).unwrap();
    while let Some(at) = bytes.windows(6).position(|w| w == b"readmf") {
        bytes[at..at + 6].copy_from_slice(b"readme");
    }
    fs::write(&archive, &bytes).unwrap();
    let mut app = app(&dir);
    app.open_archive(archive);

    assert!(
        !app.in_archive(),
        "two members under one normalized path refuse to open"
    );
    let Some(error) = &app.error else {
        panic!("the refusal is reported")
    };
    assert!(error.contains("duplicate entry"), "{error}");

    // Members whose names differ on paper but normalize to one path are refused by name.
    let normalized = zip_with(
        &dir,
        "normalized.zip",
        &[("readme.txt", b"one\n"), ("./readme.txt", b"two\n")],
    );
    app.open_archive(normalized);
    assert!(!app.in_archive(), "a normalized repeat refuses to open too");
    let Some(error) = &app.error else {
        panic!("the refusal is reported")
    };
    assert!(error.contains("duplicate entry"), "{error}");
    assert!(error.contains("readme.txt"), "{error}");

    // Names differing only by case are distinct members here, not duplicates.
    let cased = zip_with(
        &dir,
        "cased.zip",
        &[("readme.txt", b"one\n"), ("README.txt", b"two\n")],
    );
    app.open_archive(cased);
    assert!(app.in_archive(), "case alone does not make a duplicate");
    assert_eq!(names(&app).len(), 2, "both casings are listed");
}

#[test]
fn a_truncated_tar_gz_fails_the_open_instead_of_opening_empty() {
    let dir = fixture();
    let archive = tar_gz_with(&dir, "docs.tar.gz", &[("guide.md", b"# Guide\n")]);
    let bytes = fs::read(&archive).unwrap();
    fs::write(&archive, &bytes[..bytes.len() / 2]).unwrap();

    let mut app = app(&dir);
    app.open_archive(archive);

    assert!(
        !app.in_archive(),
        "a tar.gz cut in half is corrupt, not an empty archive"
    );
    let Some(error) = &app.error else {
        panic!("the failure is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
}

#[test]
fn a_windows_drive_member_loses_its_drive() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[("C:/foo.txt", b"foo\n"), ("C:\\bar\\baz.txt", b"baz\n")],
    );
    let mut app = app(&dir);
    app.open_archive(archive);

    assert!(app.in_archive(), "the error is: {:?}", app.error);
    assert_eq!(
        names(&app),
        ["bar", "foo.txt"],
        "no row is named for the drive the members carried"
    );
    app.open_id("f:bar");
    assert_eq!(names(&app), ["baz.txt"]);
}

#[cfg(unix)]
#[test]
fn extracting_a_zip_entry_keeps_its_mode_and_time() {
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, SystemTime};

    let dir = fixture();
    let path = dir.path().join("run.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .unix_permissions(0o755)
            .last_modified_time(zip::DateTime::from_date_and_time(2020, 1, 2, 3, 4, 6).unwrap());
        writer.start_file("run.sh", options).unwrap();
        writer.write_all(b"#!/bin/sh\n").unwrap();
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.open_archive(path);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:run.sh");
    app.begin_extract();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(out.display().to_string());
    app.submit_sheet(&mut rune::Tx::default());

    assert!(app.sheet.is_none(), "the sheet closes");
    let extracted = out.join("run.sh");
    assert_eq!(
        fs::read_to_string(&extracted).unwrap(),
        "#!/bin/sh\n",
        "the bytes arrive whole: {:?}",
        app.error
    );
    let metadata = fs::metadata(&extracted).unwrap();
    assert_eq!(
        metadata.mode() & 0o777,
        0o755,
        "the executable bit the zip carried survives the extraction"
    );
    let expected = chrono::DateTime::parse_from_rfc3339("2020-01-02T03:04:06Z")
        .unwrap()
        .timestamp();
    assert_eq!(
        metadata.modified().unwrap(),
        SystemTime::UNIX_EPOCH + Duration::from_secs(expected as u64),
        "the time the zip carried survives the extraction"
    );
}

#[test]
fn a_colon_in_an_archive_name_never_collides_with_a_hit_below_it() {
    let dir = fixture();
    // `xa:` rather than `a:`: a leading single-letter drive is stripped when an archive
    // is read, so the colliding pair is spelled with a longer first component.
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("xa:b.txt", b"root\n"),
            ("xa/b.txt", b"below\n"),
            ("xa%3Ab.txt", b"percent\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);

    app.search.text = "b.txt".into();
    app.apply_filter();
    let rows: Vec<(String, String, Option<String>)> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| (entry.id.clone(), entry.name.clone(), entry.relative.clone()))
        .collect();
    assert_eq!(rows.len(), 3, "all three matches are listed: {rows:?}");
    let mut ids: Vec<&str> = rows.iter().map(|(id, _, _)| id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3, "no two rows share an id: {rows:?}");
    assert!(
        rows.contains(&("f:xa%3Ab.txt".into(), "xa:b.txt".into(), None)),
        "the root row's colon escapes: {rows:?}"
    );
    assert!(
        rows.contains(&("f:xa:b.txt".into(), "b.txt".into(), Some("xa".into()))),
        "the hit below keeps its folder in its id: {rows:?}"
    );
    assert!(
        rows.contains(&("f:xa%253Ab.txt".into(), "xa%3Ab.txt".into(), None)),
        "a name spelling an escape escapes itself: {rows:?}"
    );

    // Each id selects its own row, not the first of a colliding name.
    for (id, name, relative) in &rows {
        app.select_id(id);
        let selected = app.selected_entry().expect("the row is chosen");
        assert_eq!(&selected.id, id);
        assert_eq!(&selected.name, name);
        assert_eq!(selected.relative.as_ref(), relative.as_ref());
    }
}

#[cfg(unix)]
#[test]
fn extracting_a_folder_keeps_its_folders_modes_and_times() {
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, SystemTime};

    let dir = fixture();
    let archive = tar_with(&dir, "tree.tar", |builder| {
        builder
            .append_data(
                &mut tar_header(0o750, 1_600_000_000, 0, tar::EntryType::Directory, None),
                "pkg",
                &[][..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(0o711, 1_500_000_000, 0, tar::EntryType::Directory, None),
                "pkg/sub",
                &[][..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(0o644, 1_400_000_000, 6, tar::EntryType::Regular, None),
                "pkg/sub/file.txt",
                &b"hello\n"[..],
            )
            .unwrap();
    });
    let mut app = app(&dir);
    app.open_archive(archive);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:pkg");
    extract_to(&mut app, &out);

    assert!(app.sheet.is_none(), "the sheet closes: {:?}", app.error);
    for (folder, mode, mtime) in [
        ("pkg", 0o750, 1_600_000_000u64),
        ("pkg/sub", 0o711, 1_500_000_000),
    ] {
        let metadata = fs::metadata(out.join(folder)).unwrap();
        assert_eq!(metadata.mode() & 0o777, mode, "{folder}'s mode survives");
        assert_eq!(
            metadata.modified().unwrap(),
            SystemTime::UNIX_EPOCH + Duration::from_secs(mtime),
            "{folder}'s time survives writing its contents"
        );
    }
    assert_eq!(
        fs::read_to_string(out.join("pkg/sub/file.txt")).unwrap(),
        "hello\n"
    );
}

#[cfg(unix)]
#[test]
fn extracting_a_zip_symlink_recreates_the_link_after_its_target() {
    let dir = fixture();
    let path = dir.path().join("links.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        writer
            .start_file("real.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"real\n").unwrap();
        writer
            .add_symlink(
                "link.txt",
                "real.txt",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.open_archive(path);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:link.txt");
    app.listing.toggle("f:real.txt");
    app.sync_focus();
    extract_to(&mut app, &out);

    assert!(app.sheet.is_none(), "the sheet closes: {:?}", app.error);
    let link = out.join("link.txt");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the entry extracts as a link, not as a file holding its target's name"
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("real.txt")
    );
    assert_eq!(fs::read_to_string(&link).unwrap(), "real\n");
    assert!(
        !fs::symlink_metadata(out.join("real.txt"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the target stands as the regular file it is"
    );
}

#[cfg(unix)]
#[test]
fn extracting_tar_links_recreates_them_without_writing_through() {
    let dir = fixture();
    let archive = tar_with(&dir, "links.tar", |builder| {
        builder
            .append_data(
                &mut tar_header(0o755, 1_400_000_000, 0, tar::EntryType::Directory, None),
                "pkg",
                &[][..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(0o644, 1_400_000_000, 5, tar::EntryType::Regular, None),
                "pkg/real.txt",
                &b"real\n"[..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(
                    0o777,
                    1_400_000_000,
                    0,
                    tar::EntryType::Symlink,
                    Some("real.txt"),
                ),
                "pkg/link.txt",
                &[][..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(
                    0o777,
                    1_400_000_000,
                    0,
                    tar::EntryType::Symlink,
                    Some("../sentinel.txt"),
                ),
                "pkg/escape",
                &[][..],
            )
            .unwrap();
    });
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("sentinel.txt"), "sentinel\n").unwrap();
    let mut app = app(&dir);
    app.open_archive(archive);

    app.select_id("f:pkg");
    extract_to(&mut app, &out);

    assert!(app.sheet.is_none(), "the sheet closes: {:?}", app.error);
    let link = out.join("pkg/link.txt");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::Path::new("real.txt")
    );
    assert_eq!(fs::read_to_string(&link).unwrap(), "real\n");
    let escape = out.join("pkg/escape");
    assert_eq!(
        fs::read_link(&escape).unwrap(),
        std::path::Path::new("../sentinel.txt"),
        "the link keeps the target it was stored with"
    );
    assert_eq!(
        fs::read_to_string(out.join("sentinel.txt")).unwrap(),
        "sentinel\n",
        "nothing was written through the link onto the file it points at"
    );
    assert!(
        !fs::symlink_metadata(out.join("sentinel.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn extracting_a_tar_hardlink_materializes_the_targets_contents() {
    let dir = fixture();
    let archive = tar_with(&dir, "hard.tar", |builder| {
        builder
            .append_data(
                &mut tar_header(0o644, 1_400_000_000, 8, tar::EntryType::Regular, None),
                "pkg/real.txt",
                &b"content\n"[..],
            )
            .unwrap();
        builder
            .append_data(
                &mut tar_header(
                    0o644,
                    1_400_000_000,
                    0,
                    tar::EntryType::Link,
                    Some("pkg/real.txt"),
                ),
                "pkg/copy.txt",
                &[][..],
            )
            .unwrap();
    });
    let mut app = app(&dir);
    app.open_archive(archive);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:pkg");
    extract_to(&mut app, &out);

    assert!(app.sheet.is_none(), "the sheet closes: {:?}", app.error);
    let copy = out.join("pkg/copy.txt");
    assert_eq!(fs::read_to_string(&copy).unwrap(), "content\n");
    assert!(
        !fs::symlink_metadata(&copy)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the hardlink lands as a copy of the extracted target"
    );
}

#[test]
fn extracting_a_large_entry_streams_it_whole() {
    let dir = fixture();
    let body: Vec<u8> = (0..1_000_003u32).map(|i| b'a' + (i % 26) as u8).collect();
    let archive = zip_with(&dir, "big.zip", &[("big.bin", &body)]);
    let mut app = app(&dir);
    app.open_archive(archive);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:big.bin");
    extract_to(&mut app, &out);

    assert!(app.sheet.is_none(), "the sheet closes: {:?}", app.error);
    assert_eq!(fs::read(out.join("big.bin")).unwrap(), body);
}

#[test]
fn a_corrupt_entry_mid_extract_leaves_no_partial_tree() {
    let dir = fixture();
    let path = dir.path().join("corrupt.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file("pkg/good.txt", options).unwrap();
        writer.write_all(b"good\n").unwrap();
        writer.start_file("pkg/bad.bin", options).unwrap();
        writer.write_all(&vec![b'A'; 100_000]).unwrap();
        writer.finish().unwrap();
    }
    // Flip one byte well inside the stored run: the bytes still read, and the entry's
    // own checksum is what refuses them, partway through the copy out.
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes
        .windows(8)
        .position(|window| window == b"AAAAAAAA")
        .expect("the stored run is in the file");
    bytes[at + 50_000] = b'B';
    fs::write(&path, &bytes).unwrap();

    let mut app = app(&dir);
    app.open_archive(path);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    app.select_id("f:pkg");
    extract_to(&mut app, &out);

    assert!(
        app.sheet.is_some(),
        "the failure is reported: {:?}",
        app.error
    );
    assert!(
        !out.join("pkg").exists(),
        "no part of the failed extraction is left behind"
    );
}

#[test]
fn a_failed_archive_open_leaves_the_history_where_it_was() {
    let dir = fixture();
    let bad = dir.path().join("bad.zip");
    fs::write(&bad, b"not a zip at all").unwrap();
    let root = dir.path().to_path_buf();
    let alpha = dir.path().join("alpha");
    let mut app = app(&dir);

    app.navigate(alpha.clone());
    app.settle_scan();
    assert_eq!(app.cwd, alpha);
    app.open_archive(bad.clone());
    assert!(!app.in_archive());
    let Some(error) = &app.error else {
        panic!("the failure is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
    assert_eq!(app.cwd, alpha, "the window stays where it was");
    assert!(app.can_back(), "Back still steps to the folder before");
    assert!(!app.can_forward(), "no forward step was invented");

    app.back();
    app.settle_scan();
    assert_eq!(app.cwd, root);
    assert!(app.can_forward());
    // A failed open from here must not truncate that forward step either.
    app.open_archive(bad);
    assert!(app.can_forward(), "the forward step survives the failure");
    app.forward();
    app.settle_scan();
    assert_eq!(app.cwd, alpha);
}

#[test]
fn refreshing_an_archive_shows_the_entries_it_changed_to() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("a.txt", b"a\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    assert_eq!(names(&app), ["a.txt"]);

    // The archive file changes under the window, then Refresh re-reads it.
    // Note: deleting the `mark_stale()` calls would not fail this test — the showing
    // read in `open_archive` above already cleared `fresh`, so this Refresh re-reads
    // regardless. Those calls are defensive: they cover a Refresh or watcher change
    // that arrives while `fresh` is still set, before that first read can clear it.
    zip_with(&dir, "bundle.zip", &[("a.txt", b"a\n"), ("b.txt", b"b\n")]);
    app.refresh();
    assert_eq!(names(&app), ["a.txt", "b.txt"]);
}

#[test]
fn navigating_inside_an_archive_keeps_its_rows_for_up_back_and_forward() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[("alpha/a.txt", b"a\n"), ("beta/b.txt", b"b\n")],
    );
    let mut app = app(&dir);
    app.open_archive(archive);
    assert_eq!(names(&app), ["alpha", "beta"]);

    app.open_id("f:alpha");
    assert_eq!(names(&app), ["a.txt"]);
    app.up();
    assert_eq!(names(&app), ["alpha", "beta"]);
    app.back();
    assert_eq!(names(&app), ["a.txt"], "Back returns to the folder inside");
    app.forward();
    assert_eq!(
        names(&app),
        ["alpha", "beta"],
        "Forward returns to the root"
    );
}

#[test]
fn navigating_inside_an_archive_sees_contents_changed_on_disk() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("alpha/a.txt", b"a\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    assert_eq!(names(&app), ["alpha"]);

    zip_with(
        &dir,
        "bundle.zip",
        &[("alpha/a.txt", b"a\n"), ("alpha/b.txt", b"b\n")],
    );
    app.open_id("f:alpha");
    assert_eq!(
        names(&app),
        ["a.txt", "b.txt"],
        "a changed archive is parsed again instead of reusing old rows"
    );
}

#[test]
fn reuse_of_parsed_entries_does_not_cross_archive_files() {
    let dir = fixture();
    let first = zip_with(&dir, "first.zip", &[("alpha/a.txt", b"a\n")]);
    let second = zip_with(&dir, "second.zip", &[("beta/b.txt", b"b\n")]);
    let mut app = app(&dir);
    app.open_archive(first);
    assert_eq!(names(&app), ["alpha"]);

    app.open_archive(second);
    assert_eq!(names(&app), ["beta"], "another archive gets its own parse");
}

#[test]
fn a_corrupt_replacement_is_refused_without_losing_the_open_archive() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[("alpha/a.txt", b"a\n"), ("beta/b.txt", b"b\n")],
    );
    let mut app = app(&dir);
    app.open_archive(archive.clone());
    assert_eq!(names(&app), ["alpha", "beta"]);
    assert!(!app.can_forward());

    fs::write(&archive, b"no longer a zip").unwrap();
    app.open_id("f:alpha");
    let Some(error) = &app.error else {
        panic!("the failed open is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
    assert_eq!(
        names(&app),
        ["alpha", "beta"],
        "the old root stays on screen"
    );
    assert!(!app.can_forward(), "the failure added no history step");

    zip_with(&dir, "bundle.zip", &[("alpha/a.txt", b"a\n")]);
    app.open_id("f:alpha");
    assert_eq!(names(&app), ["a.txt"], "a restored archive opens again");
}

#[test]
fn refreshing_inside_an_archive_shows_the_entries_it_changed_to() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("alpha/a.txt", b"a\n")]);
    let mut app = app(&dir);
    app.open_archive(archive);
    app.open_id("f:alpha");
    assert_eq!(names(&app), ["a.txt"]);

    zip_with(
        &dir,
        "bundle.zip",
        &[("alpha/a.txt", b"a\n"), ("alpha/b.txt", b"b\n")],
    );
    app.refresh();
    assert_eq!(
        names(&app),
        ["a.txt", "b.txt"],
        "Refresh forces a parse even inside a reused archive"
    );
}

/// Manual benchmark: navigating inside a large archive whose folders are ordinary-sized,
/// as most large archives are. Alternates `open_id`/`up` between two 100-entry folders in
/// a 50k-entry ZIP, so the timed read is the archive parse and not a 25k-row listing.
/// Run with `SHEATH_ARCHIVE_NO_REUSE=1` to measure the old re-parse path from the same binary.
///
/// ```sh
/// cargo test --release perf_archive_navigation -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_archive_navigation_sparse() {
    let dir = fixture();
    let zip_path = dir.path().join("spread.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        for folder in 0..500 {
            for i in 0..100 {
                writer
                    .start_file(
                        format!("folder{folder:03}/file{i:03}.txt"),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                writer.write_all(b"x").unwrap();
            }
        }
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.open_archive(zip_path);
    assert!(app.in_archive(), "the sparse fixture opens as an archive");
    let step = |app: &mut crate::app::App,
                folder: &str,
                open_samples: Option<&mut Vec<f64>>,
                up_samples: Option<&mut Vec<f64>>| {
        let at = std::time::Instant::now();
        app.open_id(&format!("f:{folder}"));
        if let Some(open_samples) = open_samples {
            open_samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        std::hint::black_box(app.listing.len());
        let at = std::time::Instant::now();
        app.up();
        if let Some(up_samples) = up_samples {
            up_samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        std::hint::black_box(app.listing.len());
    };
    for _ in 0..3 {
        step(&mut app, "folder000", None, None);
        step(&mut app, "folder001", None, None);
    }
    assert_eq!(app.listing.len(), 500, "all folders sit at the root");
    let mut open_samples = Vec::new();
    let mut up_samples = Vec::new();
    for _ in 0..20 {
        step(
            &mut app,
            "folder000",
            Some(&mut open_samples),
            Some(&mut up_samples),
        );
        step(
            &mut app,
            "folder001",
            Some(&mut open_samples),
            Some(&mut up_samples),
        );
    }
    let median_p95 = |samples: &mut [f64]| {
        samples.sort_by(f64::total_cmp);
        (
            samples[samples.len() / 2],
            samples[(samples.len() as f64 * 0.95) as usize],
        )
    };
    let (open_median, open_p95) = median_p95(&mut open_samples);
    let (up_median, up_p95) = median_p95(&mut up_samples);
    eprintln!(
        "perf_archive_navigation_sparse zip (50000 entries, 500 folders): \
         open median {open_median:.3} ms, p95 {open_p95:.3} ms; \
         up median {up_median:.3} ms, p95 {up_p95:.3} ms"
    );
    std::hint::black_box((open_median, up_median));
}

/// Manual benchmark: navigating inside an archive. Times alternating `open_id`/`up`
/// navigations between two large folders in a 50k-entry ZIP and a 20k-entry tar.gz,
/// each built once outside the timed region, so the cost of parsing the archive on
/// every navigation step is what the samples measure.
///
/// ```sh
/// cargo test --release perf_archive_navigation -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_archive_navigation() {
    if cfg!(debug_assertions) {
        eprintln!(
            "warning: perf_archive_navigation is running in a debug build \
             (debug_assertions); timings will be inflated — rerun with --release \
             for representative numbers"
        );
    }
    // One `open_id`/`up` pair between the archive root and one of its folders.
    // `open` and `up` samples are kept separate: they take different navigation
    // paths, so pooling them into one median would hide a regression in either.
    fn step(
        app: &mut crate::app::App,
        folder: &str,
        open_samples: Option<&mut Vec<f64>>,
        up_samples: Option<&mut Vec<f64>>,
    ) {
        let at = std::time::Instant::now();
        app.open_id(&format!("f:{folder}"));
        if let Some(open_samples) = open_samples {
            open_samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        std::hint::black_box(app.listing.len());
        let at = std::time::Instant::now();
        app.up();
        if let Some(up_samples) = up_samples {
            up_samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        std::hint::black_box(app.listing.len());
    }

    fn median_p95(samples: &mut [f64]) -> (f64, f64) {
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let p95 = samples[(samples.len() as f64 * 0.95) as usize];
        (median, p95)
    }

    fn report(label: &str, archive: &std::path::Path, per_folder: usize) {
        let dir = fixture();
        let mut app = app(&dir);
        app.open_archive(archive.to_path_buf());
        assert!(app.in_archive(), "the {label} fixture opens as an archive");
        for _ in 0..5 {
            step(&mut app, "alpha", None, None);
            step(&mut app, "beta", None, None);
        }
        assert_eq!(app.listing.len(), 2, "both folders sit at the {label} root");
        let mut open_samples = Vec::new();
        let mut up_samples = Vec::new();
        for _ in 0..20 {
            step(
                &mut app,
                "alpha",
                Some(&mut open_samples),
                Some(&mut up_samples),
            );
            step(
                &mut app,
                "beta",
                Some(&mut open_samples),
                Some(&mut up_samples),
            );
        }
        let (open_median, open_p95) = median_p95(&mut open_samples);
        let (up_median, up_p95) = median_p95(&mut up_samples);
        eprintln!(
            "perf_archive_navigation {label} ({per_folder} entries/folder): \
             open median {open_median:.3} ms, p95 {open_p95:.3} ms \
             ({} navigations); \
             up median {up_median:.3} ms, p95 {up_p95:.3} ms \
             ({} navigations)",
            open_samples.len(),
            up_samples.len()
        );
        std::hint::black_box((open_median, up_median));
    }

    let dir = fixture();
    let zip_path = dir.path().join("many.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        for folder in ["alpha", "beta"] {
            for i in 0..25_000 {
                writer
                    .start_file(
                        format!("{folder}/file{i:05}.txt"),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                writer.write_all(b"x").unwrap();
            }
        }
        writer.finish().unwrap();
    }
    report("zip", &zip_path, 25_000);

    let tar_path = dir.path().join("many.tar.gz");
    {
        let file = fs::File::create(&tar_path).unwrap();
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(gz);
        for folder in ["alpha", "beta"] {
            for i in 0..10_000 {
                let mut header = tar::Header::new_gnu();
                header.set_size(1);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, format!("{folder}/file{i:05}.txt"), &b"x"[..])
                    .unwrap();
            }
        }
        builder.into_inner().unwrap().finish().unwrap();
    }
    report("tar.gz", &tar_path, 10_000);
}
