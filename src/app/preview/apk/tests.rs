use super::*;
use std::io::Write;

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
    let picture = RgbaImage::from_pixel(width, height, Rgba(color));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(picture.as_raw(), width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn listed_package() -> Vec<u8> {
    let small = png(16, 16, [200, 40, 40, 255]);
    let large = png(96, 96, [40, 90, 200, 255]);
    let mut package = zip::ZipWriter::new(Cursor::new(Vec::new()));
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

fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut package = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in entries {
        package
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        package.write_all(body).unwrap();
    }
    package.finish().unwrap().into_inner()
}

/// A UTF-8 Android string pool chunk, with pool-relative offsets at the top.
fn string_pool(strings: &[&str]) -> Vec<u8> {
    let strings_start = 28 + strings.len() * 4;
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for string in strings {
        offsets.push(data.len() as u32);
        let bytes = string.as_bytes();
        assert!(bytes.len() < 0x80);
        data.push(bytes.len() as u8);
        data.push(bytes.len() as u8);
        data.extend_from_slice(bytes);
        data.push(0);
    }
    let size = strings_start + data.len();
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&0x0001u16.to_le_bytes());
    chunk.extend_from_slice(&28u16.to_le_bytes());
    chunk.extend_from_slice(&(size as u32).to_le_bytes());
    chunk.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    chunk.extend_from_slice(&0x100u32.to_le_bytes());
    chunk.extend_from_slice(&(strings_start as u32).to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    for offset in offsets {
        chunk.extend_from_slice(&offset.to_le_bytes());
    }
    chunk.extend_from_slice(&data);
    chunk
}

fn start_element(name: u32, attrs: &[(u32, u8, u32)]) -> Vec<u8> {
    let size = 36 + attrs.len() * 20;
    let mut chunk = Vec::with_capacity(size);
    chunk.extend_from_slice(&0x0102u16.to_le_bytes());
    chunk.extend_from_slice(&16u16.to_le_bytes());
    chunk.extend_from_slice(&(size as u32).to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    chunk.extend_from_slice(&name.to_le_bytes());
    chunk.extend_from_slice(&20u16.to_le_bytes());
    chunk.extend_from_slice(&20u16.to_le_bytes());
    chunk.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
    for _ in 0..3 {
        chunk.extend_from_slice(&0u16.to_le_bytes());
    }
    for (attr, kind, data) in attrs {
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&attr.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&8u16.to_le_bytes());
        chunk.push(0);
        chunk.push(*kind);
        chunk.extend_from_slice(&data.to_le_bytes());
    }
    chunk
}

fn end_element() -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&0x0103u16.to_le_bytes());
    chunk.extend_from_slice(&8u16.to_le_bytes());
    chunk.extend_from_slice(&8u32.to_le_bytes());
    chunk
}

/// Android binary XML around the supplied body chunks.
fn binary_xml(strings: &[&str], body: &[u8]) -> Vec<u8> {
    let pool = string_pool(strings);
    let size = 8 + pool.len() + body.len();
    let mut document = Vec::with_capacity(size);
    document.extend_from_slice(&0x0003u16.to_le_bytes());
    document.extend_from_slice(&8u16.to_le_bytes());
    document.extend_from_slice(&(size as u32).to_le_bytes());
    document.extend_from_slice(&pool);
    document.extend_from_slice(body);
    document
}

fn manifest() -> Vec<u8> {
    let strings = ["manifest", "application", "icon"];
    let mut body = Vec::new();
    body.extend_from_slice(&start_element(0, &[]));
    body.extend_from_slice(&start_element(1, &[(2, 0x01, 0x7f01_0000)]));
    body.extend_from_slice(&end_element());
    body.extend_from_slice(&end_element());
    binary_xml(&strings, &body)
}

fn vector_xml() -> Vec<u8> {
    let strings = [
        "vector",
        "viewportWidth",
        "viewportHeight",
        "path",
        "pathData",
        "fillColor",
        "M0,0L10,10",
    ];
    let mut body = Vec::new();
    body.extend_from_slice(&start_element(
        0,
        &[(1, 0x04, 108.0f32.to_bits()), (2, 0x04, 108.0f32.to_bits())],
    ));
    body.extend_from_slice(&start_element(3, &[(4, 0x03, 6), (5, 0x10, 0xff00_ff00)]));
    body.extend_from_slice(&end_element());
    body.extend_from_slice(&end_element());
    binary_xml(&strings, &body)
}

fn adaptive_xml() -> Vec<u8> {
    let strings = ["adaptive-icon", "background", "foreground", "drawable"];
    let mut body = Vec::new();
    body.extend_from_slice(&start_element(0, &[]));
    body.extend_from_slice(&start_element(1, &[(3, 0x01, 0x7f01_0001)]));
    body.extend_from_slice(&end_element());
    body.extend_from_slice(&start_element(2, &[(3, 0x01, 0x7f01_0002)]));
    body.extend_from_slice(&end_element());
    body.extend_from_slice(&end_element());
    binary_xml(&strings, &body)
}

/// A resource table mapping 0x7f01_0000, 0x7f01_0001, ... to the supplied paths.
fn resource_table(paths: &[&str]) -> Vec<u8> {
    let global = string_pool(paths);
    let count = paths.len();
    let header = 64usize;
    let entries_start = header + count * 4;
    let type_size = entries_start + count * 12;
    let package_header = 32usize;
    let package_size = package_header + type_size;
    let total = 12 + global.len() + package_size;
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(&0x0002u16.to_le_bytes());
    bytes.extend_from_slice(&12u16.to_le_bytes());
    bytes.extend_from_slice(&(total as u32).to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&global);
    bytes.extend_from_slice(&0x0200u16.to_le_bytes());
    bytes.extend_from_slice(&(package_header as u16).to_le_bytes());
    bytes.extend_from_slice(&(package_size as u32).to_le_bytes());
    bytes.push(0x7f);
    bytes.resize(bytes.len() + package_header - 9, 0);
    let type_at = bytes.len();
    bytes.extend_from_slice(&0x0201u16.to_le_bytes());
    bytes.extend_from_slice(&(header as u16).to_le_bytes());
    bytes.extend_from_slice(&(type_size as u32).to_le_bytes());
    bytes.push(1);
    bytes.resize(type_at + 12, 0);
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    bytes.extend_from_slice(&(entries_start as u32).to_le_bytes());
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.resize(type_at + 36, 0);
    bytes.resize(type_at + header, 0);
    for index in 0..count {
        bytes.extend_from_slice(&((index * 12) as u32).to_le_bytes());
    }
    for index in 0..count {
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&8u16.to_le_bytes());
        bytes.push(0);
        bytes.push(0x03);
        bytes.extend_from_slice(&(index as u32).to_le_bytes());
    }
    assert_eq!(bytes.len(), total);
    bytes
}

#[test]
fn the_densest_launcher_icon_wins_and_other_resources_do_not() {
    let small = rank("res/mipmap-mdpi/ic_launcher.png").unwrap();
    let large = rank("res/mipmap-xxxhdpi-v4/ic_launcher.png").unwrap();
    assert!(large > small, "the densest launcher icon wins");
    assert!(
        rank("res/mipmap-hdpi/app_logo.png").is_some(),
        "an unnamed mipmap is a last resort"
    );
    assert!(rank("res/mipmap-anydpi-v26/ic_launcher.xml").is_none());
    assert!(rank("res/mipmap-hdpi/ic_launcher_background.png").is_none());
    assert!(rank("res/drawable-hdpi/splash.png").is_none());
    assert!(rank("res/drawable-hdpi/panel.9.png").is_none());
    assert!(rank("assets/photo.png").is_none());
}

#[test]
fn file_backed_and_byte_icons_match_for_a_listed_package() {
    let bytes = listed_package();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.apk");
    std::fs::write(&path, &bytes).unwrap();
    let from_bytes = icon(&bytes, 128);
    let from_file = icon_file(&path, 128);
    match (from_bytes, from_file) {
        (
            Decoded::Rgba {
                width: w1,
                height: h1,
                pixels: p1,
            },
            Decoded::Rgba {
                width: w2,
                height: h2,
                pixels: p2,
            },
        ) => {
            assert_eq!((w1, h1), (w2, h2));
            assert_eq!(p1, p2);
            assert_eq!((w2, h2), (96, 96), "the densest listed icon wins");
        }
        _ => panic!("both decoders must return the same RGBA icon"),
    }
}

#[test]
fn file_backed_named_raster_icon_matches_the_byte_path() {
    let picture = png(48, 48, [30, 160, 200, 255]);
    let table = resource_table(&["res/icon.png"]);
    let bytes = package(&[
        ("AndroidManifest.xml", &manifest()),
        ("resources.arsc", &table),
        ("res/icon.png", &picture),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.apk");
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        icon(&bytes, 128),
        Decoded::Rgba {
            width: 48,
            height: 48,
            ..
        }
    ));
    assert!(matches!(
        icon_file(&path, 128),
        Decoded::Rgba {
            width: 48,
            height: 48,
            ..
        }
    ));
}

#[test]
fn file_backed_named_vector_icon_matches_the_byte_path() {
    let vector = vector_xml();
    let table = resource_table(&["res/icon.xml"]);
    assert!(axml::parse(&manifest()).is_some(), "test manifest parses");
    assert!(axml::parse(&vector).is_some(), "test vector parses");
    let bytes = package(&[
        ("AndroidManifest.xml", &manifest()),
        ("resources.arsc", &table),
        ("res/icon.xml", &vector),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.apk");
    std::fs::write(&path, &bytes).unwrap();
    for decoded in [icon(&bytes, 96), icon_file(&path, 96)] {
        match decoded {
            Decoded::Svg(svg) => {
                let svg = String::from_utf8(svg).unwrap();
                assert!(svg.contains(r#"viewBox="0 0 108 108""#), "{svg}");
                assert!(svg.contains("#00ff00"), "{svg}");
            }
            Decoded::Failed(err) => panic!("vector icon failed: {err}"),
            _ => panic!("a vector icon must become SVG"),
        }
    }
}

#[test]
fn file_backed_adaptive_icon_draws_its_vector_layers() {
    let vector = vector_xml();
    let adaptive = adaptive_xml();
    let document = axml::parse(&adaptive).expect("test adaptive icon parses");
    assert_eq!(
        document.root.children.len(),
        2,
        "both layers are in the drawing"
    );
    assert_eq!(
        document.root.child("background").unwrap().attr("drawable"),
        Some(&axml::Value::Ref(0x7f01_0001))
    );
    assert_eq!(
        document.root.child("foreground").unwrap().attr("drawable"),
        Some(&axml::Value::Ref(0x7f01_0002))
    );
    assert_eq!(axml::parse(&vector).unwrap().root.children.len(), 1);
    let table = resource_table(&["res/icon.xml", "res/bg.xml", "res/fg.xml"]);
    let parsed = table::parse(&table).expect("test table parses");
    assert!(
        matches!(parsed.resolve(0x7f01_0000), Some(Resource::Path(ref p)) if p == "res/icon.xml")
    );
    assert!(
        matches!(parsed.resolve(0x7f01_0001), Some(Resource::Path(ref p)) if p == "res/bg.xml")
    );
    assert!(
        matches!(parsed.resolve(0x7f01_0002), Some(Resource::Path(ref p)) if p == "res/fg.xml")
    );
    let layer = axml::parse(&vector).unwrap();
    let direct = vector::adaptive(&[&layer.root, &layer.root], &parsed).unwrap();
    assert_eq!(
        direct.matches("#00ff00").count(),
        2,
        "direct adaptive: {direct}"
    );
    let bytes = package(&[
        ("AndroidManifest.xml", &manifest()),
        ("resources.arsc", &table),
        ("res/icon.xml", &adaptive),
        ("res/bg.xml", &vector),
        ("res/fg.xml", &vector),
    ]);
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
    assert!(read(&mut archive, "res/bg.xml").is_some(), "bg layer bytes");
    assert!(read(&mut archive, "res/fg.xml").is_some(), "fg layer bytes");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.apk");
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(icon(&bytes, 96), Decoded::Svg(_)));
    match icon_file(&path, 96) {
        Decoded::Svg(svg) => {
            let svg = String::from_utf8(svg).unwrap();
            assert_eq!(
                svg.matches("#00ff00").count(),
                2,
                "both layers are drawn: {svg}"
            );
        }
        Decoded::Failed(err) => panic!("adaptive icon failed: {err}"),
        _ => panic!("an adaptive icon must become SVG"),
    }
}

#[test]
fn missing_corrupt_and_iconless_packages_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        icon_file(&dir.path().join("missing.apk"), 64),
        Decoded::Failed(_)
    ));
    let corrupt = dir.path().join("corrupt.apk");
    std::fs::write(&corrupt, b"not a zip").unwrap();
    assert!(matches!(icon_file(&corrupt, 64), Decoded::Failed(_)));
    let empty = package(&[("notes.txt", b"hello")]);
    let empty_path = dir.path().join("empty.apk");
    std::fs::write(&empty_path, empty).unwrap();
    assert!(matches!(icon_file(&empty_path, 64), Decoded::Failed(_)));
}

#[test]
fn entry_reads_are_bounded_by_declared_size_and_actual_bytes() {
    let mut declared_too_big: &[u8] = b"abcdef";
    assert!(read_zip_entry(&mut declared_too_big, 6, 3).is_err());
    let mut actual_too_big: &[u8] = b"abcdef";
    assert!(read_zip_entry(&mut actual_too_big, 2, 3).is_err());
    let mut within: &[u8] = b"abc";
    assert_eq!(read_zip_entry(&mut within, 3, 3).unwrap(), b"abc");
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_apk_large_package_icon() {
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.apk");
    let large = png(96, 96, [40, 90, 200, 255]);
    let file = std::fs::File::create(&path).unwrap();
    let mut package = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    package.start_file("assets/payload.bin", stored).unwrap();
    let zeros = [0u8; 64 * 1024];
    let mut remaining = 270 * 1024 * 1024usize;
    while remaining > 0 {
        let take = remaining.min(zeros.len());
        package.write_all(&zeros[..take]).unwrap();
        remaining -= take;
    }
    package
        .start_file(
            "res/mipmap-xxxhdpi/ic_launcher.png",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    package.write_all(&large).unwrap();
    package.finish().unwrap();
    let mut old_ms = Vec::new();
    for _ in 0..5 {
        let at = Instant::now();
        let bytes = std::fs::read(&path).unwrap();
        let decoded = super::icon(&bytes, 96);
        old_ms.push(at.elapsed().as_secs_f64() * 1e3);
        assert!(matches!(decoded, Decoded::Rgba { .. }));
    }
    let mut new_ms = Vec::new();
    for _ in 0..9 {
        let at = Instant::now();
        let decoded = super::icon_file(&path, 96);
        new_ms.push(at.elapsed().as_secs_f64() * 1e3);
        assert!(matches!(decoded, Decoded::Rgba { .. }));
    }
    old_ms.sort_by(f64::total_cmp);
    new_ms.sort_by(f64::total_cmp);
    let old = old_ms[old_ms.len() / 2];
    let new = new_ms[new_ms.len() / 2];
    println!(
        "perf_apk_large_package_icon 270 MiB APK: old whole-file {old:.3} ms, file-backed {new:.3} ms ({:.1}x)",
        old / new
    );
}
