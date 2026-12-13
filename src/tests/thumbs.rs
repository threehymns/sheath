//! Image thumbnails: a setting on by default, small decodes the rows ask for, and nothing for
//! files that are not pictures or will not decode.

use super::helpers::*;
use crate::settings::{Setting, Settings};
#[cfg(not(target_arch = "wasm32"))]
use std::fs;

fn write_png(path: &std::path::Path, width: u32, height: u32) {
    fs::write(path, png_bytes(width, height, [30, 160, 200, 255])).unwrap();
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

fn set_modified(path: &std::path::Path, when: std::time::SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(when))
        .unwrap();
}

fn app_with_image() -> (tempfile::TempDir, crate::app::App) {
    let dir = fixture();
    write_png(&dir.path().join("photo.png"), 64, 48);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    (dir, app)
}

#[test]
fn thumbnails_are_on_by_default_and_name_their_setting() {
    assert!(Settings::default().show_thumbnails, "thumbnails start on");
    assert!(Setting::ShowThumbnails.default_on());
    assert_eq!(Setting::ShowThumbnails.name(), "show-thumbnails");
    assert_eq!(Setting::ShowThumbnails.id(), "thumbnails");
}

#[test]
fn the_thumbnail_setting_saves_to_the_config_file() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "setting-thumbnails");
    assert!(
        !rt.state.config.show_thumbnails,
        "the switch turns thumbnails off"
    );
    click(&mut rt, "close-settings");

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("show-thumbnails #false"), "{config}");
    assert!(!saved_settings(&dir).show_thumbnails);
}

#[test]
fn a_picture_lands_as_a_thumbnail_ready_to_draw() {
    let (_dir, mut app) = app_with_image();
    assert!(app.settle_thumbs(), "landing a thumbnail asks for a redraw");
    let entry = app
        .listing
        .find("f:photo.png")
        .expect("the picture is in the folder");
    assert!(entry.is_image, "the entry knows the file is a picture");
    let thumb = app
        .thumbnail(entry)
        .unwrap_or_else(|| panic!("the thumbnail landed"));
    assert!(thumb.is_ready(), "and it is ready for that frame to draw");
    assert_eq!(
        thumb.size(),
        Some([64, 48]),
        "a small picture keeps its size"
    );
}

#[test]
fn a_large_picture_decodes_at_thumbnail_size() {
    let dir = fixture();
    {
        use image::codecs::jpeg::JpegEncoder;
        use image::{ExtendedColorType, RgbImage};
        let image = RgbImage::from_pixel(2000, 1000, image::Rgb([200, 60, 30]));
        let mut file = fs::File::create(dir.path().join("photo.jpg")).unwrap();
        JpegEncoder::new(&mut file)
            .encode(image.as_raw(), 2000, 1000, ExtendedColorType::Rgb8)
            .unwrap();
    }
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.settle_thumbs();
    let entry = app.listing.find("f:photo.jpg").unwrap();
    let [width, height] = app
        .thumbnail(entry)
        .expect("the thumbnail landed")
        .size()
        .unwrap();
    assert!(
        width <= 96 && height <= 96,
        "a big picture is decoded at the thumbnail size, not {width}×{height}"
    );
}

#[test]
fn a_picture_that_will_not_decode_keeps_no_thumbnail() {
    let dir = fixture();
    // A valid PNG signature with no chunks behind it: sniffed as PNG, then fails to decode.
    fs::write(dir.path().join("broken.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.settle_thumbs();
    let entry = app.listing.find("f:broken.png").unwrap();
    assert!(
        entry.is_image,
        "the entry still knows it is meant to be a picture"
    );
    assert!(
        app.thumbnail(entry).is_none(),
        "and it has no thumbnail to show"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_apk_uses_its_launcher_icon_as_a_thumbnail() {
    use std::io::Write;
    let dir = fixture();
    let small = png_bytes(16, 16, [200, 40, 40, 255]);
    let large = png_bytes(96, 96, [40, 90, 200, 255]);
    {
        let mut package =
            zip::ZipWriter::new(fs::File::create(dir.path().join("app.apk")).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, picture) in [
            ("res/mipmap-mdpi/ic_launcher.png", &small),
            ("res/mipmap-xxxhdpi/ic_launcher.png", &large),
            ("res/mipmap-xxxhdpi/ic_launcher_background.png", &small),
        ] {
            package.start_file(name, options).unwrap();
            package.write_all(picture).unwrap();
        }
        package.finish().unwrap();
    }
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    assert!(app.settle_thumbs(), "the icon lands as a thumbnail");
    let entry = app
        .listing
        .find("f:app.apk")
        .expect("the package is in the folder");
    assert!(entry.is_apk, "the entry knows the file is an APK");
    assert!(!entry.is_image, "an APK is not a picture");
    let thumb = app
        .thumbnail(entry)
        .unwrap_or_else(|| panic!("the launcher icon landed"));
    assert_eq!(
        thumb.size(),
        Some([96, 96]),
        "the densest launcher icon is the thumbnail"
    );
}

#[test]
fn a_file_that_is_not_a_picture_asks_for_no_thumbnail() {
    let dir = fixture();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.settle_thumbs();
    let entry = app.listing.find("f:notes.md").unwrap();
    assert!(!entry.is_image, "the entry knows the file is not a picture");
    assert!(app.thumbnail(entry).is_none(), "and there is no thumbnail");
}

#[test]
fn only_the_window_pictures_are_asked_for() {
    let dir = fixture();
    for i in 0..120 {
        fs::write(dir.path().join(format!("f{i:03}.txt")), "x").unwrap();
    }
    write_png(&dir.path().join("zzz.png"), 32, 32);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.rows_view = [0.0, 0.0, 800.0, 300.0];
    app.settle_thumbs();
    let entry = app.listing.find("f:zzz.png").unwrap();
    assert!(
        app.thumbnail(entry).is_none(),
        "a picture past the window has not been decoded"
    );
    app.rows_view = [0.0, 0.0, 800.0, 100_000.0];
    app.settle_thumbs();
    let entry = app
        .listing
        .find("f:zzz.png")
        .map(|entry| (entry.path.clone(), entry.modified, entry.size))
        .unwrap();
    assert!(
        app.thumbnail_at(&entry.0, entry.1, entry.2).is_some(),
        "once it is in the window, it decodes"
    );
}

#[test]
fn before_the_first_layout_the_grid_asks_only_for_the_first_page() {
    let dir = fixture();
    for i in 0..120 {
        write_png(&dir.path().join(format!("img{i:03}.png")), 32, 32);
    }
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.layout = crate::app::Layout::Grid;
    app.rows_view = [0.0; 4];
    app.settle_thumbs();
    let entry = app.listing.find("f:img000.png").unwrap();
    assert!(
        app.thumbnail(entry).is_some(),
        "a picture on the first page decodes before layout"
    );
    let entry = app.listing.find("f:img060.png").unwrap();
    assert!(
        app.thumbnail(entry).is_none(),
        "a picture past the first page is not asked for before layout"
    );
    app.rows_view = [0.0, 0.0, 800.0, 100_000.0];
    app.settle_thumbs();
    let entry = app.listing.find("f:img060.png").unwrap();
    assert!(
        app.thumbnail(entry).is_some(),
        "once the viewport is sized, the wider window asks for it"
    );
}

#[test]
fn the_window_keeps_its_thumbnails_past_the_offscreen_cache_limit() {
    let dir = fixture();
    for i in 0..280 {
        write_png(&dir.path().join(format!("img{i:03}.png")), 32, 32);
    }
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.rows_view = [0.0, 0.0, 800.0, 100_000.0];
    app.settle_thumbs();

    let missing: Vec<&str> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .filter(|entry| {
            entry.is_image
                && app
                    .thumbnail_at(&entry.path, entry.modified, entry.size)
                    .is_none()
        })
        .map(|entry| entry.name.as_str())
        .collect();
    assert!(
        missing.is_empty(),
        "every visible picture keeps its thumbnail: {}",
        missing.len()
    );

    // A second request pass does not trade any of them for newer decodes.
    app.settle_thumbs();
    let missing: Vec<&str> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .filter(|entry| {
            entry.is_image
                && app
                    .thumbnail_at(&entry.path, entry.modified, entry.size)
                    .is_none()
        })
        .map(|entry| entry.name.as_str())
        .collect();
    assert!(missing.is_empty(), "still kept: {missing:?}");
}

#[test]
fn a_thumbnail_shows_in_the_list_and_the_grid() {
    let (_dir, app) = app_with_image();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.settle_thumbs();
    rt.frame(0.1);
    assert!(
        rt.find("thumb-f:photo.png").is_some(),
        "the list shows the thumbnail"
    );
    click(&mut rt, "toggle-layout");
    rt.state.settle_thumbs();
    rt.frame(0.1);
    assert!(
        rt.find("thumb-f:photo.png").is_some(),
        "the grid shows the thumbnail too"
    );
}

#[test]
fn turning_thumbnails_off_takes_the_picture_out_of_the_list() {
    let (_dir, app) = app_with_image();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.settle_thumbs();
    rt.frame(0.1);
    assert!(rt.find("thumb-f:photo.png").is_some());

    click(&mut rt, "open-settings");
    scroll_settings_into_view(&mut rt, "setting-thumbnails");
    click(&mut rt, "setting-thumbnails");
    assert!(!rt.state.config.show_thumbnails);
    click(&mut rt, "close-settings");
    rt.frame(0.1);
    assert!(
        rt.find("thumb-f:photo.png").is_none(),
        "with thumbnails off, the row goes back to its file icon"
    );
}

#[test]
fn a_same_time_size_change_redecodes_the_thumbnail() {
    // A picture large enough to be decoded here rather than handed to Rune's path-keyed file
    // cache, so a re-decode is visible in the thumbnail's own size.
    let dir = fixture();
    let path = dir.path().join("photo.png");
    write_png(&path, 512, 384);
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.settle_thumbs();
    let (path, modified, size) = {
        let entry = app.listing.find("f:photo.png").unwrap();
        assert_eq!(
            app.thumbnail(entry).unwrap().size(),
            Some([96, 72]),
            "the first picture is the thumbnail"
        );
        (entry.path.clone(), entry.modified.unwrap(), entry.size)
    };

    // A rewrite at a new size, stamped with the very same edit time.
    write_png(&path, 384, 512);
    assert_ne!(
        fs::metadata(&path).unwrap().len(),
        size,
        "the rewrite really is a different size"
    );
    set_modified(&path, modified);

    app.refresh();
    app.settle_scan();
    app.settle_thumbs();
    let entry = app.listing.find("f:photo.png").unwrap();
    assert_eq!(entry.modified, Some(modified), "and the same edit time");
    assert_ne!(entry.size, size, "but a new size");
    assert_eq!(
        app.thumbnail(entry)
            .expect("the resized picture re-decoded")
            .size(),
        Some([72, 96]),
        "the new thumbnail is the new picture, not the kept render"
    );
}

#[test]
fn a_failed_picture_is_retried_after_a_same_time_size_change() {
    let dir = fixture();
    fs::write(dir.path().join("broken.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.settle_thumbs();
    let (path, modified) = {
        let entry = app.listing.find("f:broken.png").unwrap();
        assert!(app.thumbnail(entry).is_none(), "it will not decode");
        (entry.path.clone(), entry.modified.unwrap())
    };

    write_png(&path, 16, 16);
    set_modified(&path, modified);
    app.refresh();
    app.settle_scan();
    app.settle_thumbs();
    let entry = app.listing.find("f:broken.png").unwrap();
    assert!(
        app.thumbnail(entry).is_some(),
        "the failure was remembered under the old size, so the new file is asked for"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_apk_previews_as_a_picture_in_the_inspector() {
    use crate::app::Preview;
    use std::io::Write;
    let dir = fixture();
    let small = png_bytes(16, 16, [200, 40, 40, 255]);
    let large = png_bytes(96, 96, [40, 90, 200, 255]);
    {
        let mut package =
            zip::ZipWriter::new(fs::File::create(dir.path().join("app.apk")).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, picture) in [
            ("res/mipmap-mdpi/ic_launcher.png", &small),
            ("res/mipmap-xxxhdpi/ic_launcher.png", &large),
        ] {
            package.start_file(name, options).unwrap();
            package.write_all(picture).unwrap();
        }
        package.finish().unwrap();
    }
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.select_id("f:app.apk");
    assert!(
        matches!(app.preview, Some(Preview::Image)),
        "an APK opens as a picture, like its thumbnail does"
    );
    app.settle_preview();
    assert!(app.preview_error.is_none(), "{:?}", app.preview_error);
    let image = app
        .preview_image
        .as_ref()
        .expect("the launcher icon decoded");
    assert_eq!(image.size(), Some([96, 96]), "the densest launcher icon");
}
