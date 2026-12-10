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
    // Rename is the fourth item; in an archive it is disabled, so picking it does nothing —
    // no sheet, and above all no read-only error after the fact.
    click(&mut rt, "row-menu-item4");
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
        app.listing.focused().as_deref(),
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
    let error = app
        .error
        .as_ref()
        .map(String::as_str)
        .expect("the refusal is reported");
    assert!(error.contains("duplicate entry"), "{error}");

    // Members whose names differ on paper but normalize to one path are refused by name.
    let normalized = zip_with(
        &dir,
        "normalized.zip",
        &[("readme.txt", b"one\n"), ("./readme.txt", b"two\n")],
    );
    app.open_archive(normalized);
    assert!(!app.in_archive(), "a normalized repeat refuses to open too");
    let error = app
        .error
        .as_ref()
        .map(String::as_str)
        .expect("the refusal is reported");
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
    let error = app
        .error
        .as_ref()
        .map(String::as_str)
        .expect("the failure is reported");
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
