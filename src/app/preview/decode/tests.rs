use super::*;
use std::io::Write;

fn listed_apk() -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
    let picture = RgbaImage::from_pixel(16, 16, Rgba([200, 40, 40, 255]));
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(picture.as_raw(), 16, 16, ExtendedColorType::Rgba8)
        .unwrap();
    let mut package = zip::ZipWriter::new(Cursor::new(Vec::new()));
    package
        .start_file(
            "res/mipmap-mdpi/ic_launcher.png",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    package.write_all(&png).unwrap();
    package.finish().unwrap().into_inner()
}

#[test]
fn an_apk_preview_is_read_from_disk_without_the_whole_file_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.apk");
    std::fs::write(&path, listed_apk()).unwrap();
    // The listing-reported size is above the whole-file image cap; an APK must still
    // decode because only its small entries are read.
    let key = Key::file(&path, None, MAX_ALLOC + 1, 64);
    match decode_file(&key, "apk") {
        Decoded::Rgba {
            width,
            height,
            pixels,
        } => {
            assert_eq!((width, height), (16, 16));
            assert_eq!(pixels.len(), 16 * 16 * 4);
        }
        _ => panic!("an oversized APK key should still decode its small icon"),
    }
}
