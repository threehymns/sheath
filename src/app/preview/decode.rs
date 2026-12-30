//! The native decoders behind a preview: decode no larger than the inspector draws.
//!
//! A preview asks for at most `key.pixels` on a side. JPEG shrinks by DCT scale, which costs a
//! fraction of a full decode; PNG, BMP, GIF, WebP, TIFF, ICO, AVIF and HEIC have no scaled decode
//! in the crates this app uses, so they decode whole and shrink before Rune builds its mips.
//! SVG, and anything Rune's cache reads better, is handed to Rune instead.

use super::{Decoded, Key, apk};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use rune::{Image, ImageCache, ImageId};
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_SIDE: u32 = 8_192;
const MAX_ALLOC: u64 = 256 * 1024 * 1024;
/// The largest image the decoders accept, in pixels: the allocation budget at four bytes a
/// pixel, matching the image crate's limits.
const MAX_PIXELS: u64 = MAX_ALLOC / 4;

pub(crate) fn decode(key: &Key) -> Decoded {
    let extension = key
        .path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    // A file inside an archive has no path Rune's cache could read, so even an SVG is decoded
    // from the bytes fetched for the key.
    if matches!(extension.as_str(), "svg" | "svgz") && key.archive.is_none() {
        return Decoded::ViaRune(key.path.clone());
    }
    match &key.archive {
        // On this worker, after the size the key carries has already refused an entry too
        // large to fetch. The read itself is capped again inside the archive reader.
        Some(source) => {
            if key.size > crate::app::archive::MAX_ARCHIVE_PREVIEW_BYTES {
                return Decoded::Failed("That picture is too large to preview.".into());
            }
            match crate::app::archive::read_entry_bounded(
                &source.file,
                &source.source,
                crate::app::archive::MAX_ARCHIVE_PREVIEW_BYTES,
            ) {
                Ok(bytes) => embedded(&bytes, &extension, key),
                Err(err) => Decoded::Failed(err),
            }
        }
        None => decode_file(key, &extension),
    }
}

/// Decode a picture on disk without reading it whole: refuse oversized/non-regular files
/// from metadata before opening, sniff format from its first bytes, then stream-decode
/// the raster. A small PNG/JPEG still goes to Rune by path if its header fits whole.
fn decode_file(key: &Key, extension: &str) -> Decoded {
    if key.size > MAX_ALLOC {
        return Decoded::Failed("That picture is too large to preview.".into());
    }
    let meta = match std::fs::metadata(&key.path) {
        Ok(meta) => meta,
        Err(err) => return Decoded::Failed(err.to_string()),
    };
    if !meta.is_file() {
        return Decoded::Failed(format!("{}: not a regular file", key.path.display()));
    }
    if meta.len() > MAX_ALLOC {
        return Decoded::Failed("That picture is too large to preview.".into());
    }
    // APK (ZIP launcher icon) and AVIF/HEIC (codecs the image crate lacks) keep their
    // byte-based decoders, fed by the bounded read.
    match extension {
        "apk" => match read_bounded(&key.path) {
            Ok(bytes) => apk::icon(&bytes, key.pixels),
            Err(err) => Decoded::Failed(err),
        },
        "avif" => match read_bounded(&key.path) {
            Ok(bytes) => avif(&bytes, key),
            Err(err) => Decoded::Failed(err),
        },
        "heic" | "heif" => match read_bounded(&key.path) {
            Ok(bytes) => heic(&bytes, key),
            Err(err) => Decoded::Failed(err),
        },
        _ => {
            let file = match std::fs::File::open(&key.path) {
                Ok(file) => file,
                Err(err) => return Decoded::Failed(err.to_string()),
            };
            let reader = match ImageReader::new(BufReader::new(file)).with_guessed_format() {
                Ok(reader) => reader,
                Err(err) => return Decoded::Failed(err.to_string()),
            };
            // Rune decodes PNG itself, so a small one is still handed over; the formats
            // below it cannot read, so those are decoded here whatever their size. SVG
            // (sniffed by Rune) and anything else Rune's cache either decodes or reports
            // in the inspector as before.
            match reader.format() {
                Some(ImageFormat::Jpeg) => jpeg(reader.into_inner(), key),
                Some(ImageFormat::Png) => raster_reader(reader, key, true),
                Some(format) if extra_raster(format) => raster_reader(reader, key, false),
                _ => Decoded::ViaRune(key.path.clone()),
            }
        }
    }
}

/// Hand a rewritten file's bytes to Rune under `id`, the key for the identity that rewrote it,
/// instead of by path: Rune's path-keyed file cache would recall the picture it still holds
/// for that path. A raster goes as encoded bytes, which Rune decodes exactly as it decodes a
/// file's bytes; a drawing goes as bytes sized for the preview, as `file` sizes it, because
/// encoded bytes alone would rasterize at the drawing's own size. `None` is a file that could
/// not be read within the decoders' allocation limit, and the caller asks by path as before.
///
/// This is the worker's second read of the file — the decode that chose `ViaRune` already
/// sniffed it — paid only for a rewrite Rune's cache is stale for.
pub(super) fn keyed_image(
    cache: &ImageCache,
    path: &Path,
    id: ImageId,
    size_pt: f32,
    scale: f32,
) -> Option<Image> {
    let bytes = read_bounded(path).ok()?;
    let svg_extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "svg" | "svgz"));
    if svg_extension || is_svg(&bytes) {
        // An svgz is the drawing gzipped; plain bytes under an .svgz name go as they are,
        // as the archive path in `embedded` hands them over.
        let svg = if bytes.starts_with(&[0x1f, 0x8b]) {
            gunzip(&bytes).ok()?
        } else {
            bytes
        };
        Some(cache.svg(svg, size_pt, scale))
    } else {
        Some(cache.load_keyed(id, bytes))
    }
}

/// Whether the bytes are a drawing, by Rune's own tell: gzip, or markup after an optional BOM
/// and whitespace. No raster format starts with `<`.
fn is_svg(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
}

/// Read a regular file up to the decoders' allocation limit, refusing anything else before it
/// is opened so a special file cannot block or grow without bound on the worker.
fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|err| err.to_string())?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    if meta.len() > MAX_ALLOC {
        return Err(format!("{}: file is too large", path.display()));
    }
    let mut file = std::fs::File::open(path).map_err(|err| err.to_string())?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.by_ref()
        .take(MAX_ALLOC + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > MAX_ALLOC {
        return Err(format!("{}: file is too large", path.display()));
    }
    Ok(bytes)
}

/// Gunzip an svgz, capped at the decoders' own allocation limit so a small gzipped file
/// cannot expand without bound on the worker.
fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut svg = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(MAX_ALLOC + 1)
        .read_to_end(&mut svg)
        .map_err(|err| err.to_string())?;
    if svg.len() as u64 > MAX_ALLOC {
        return Err("the drawing it holds is too large".into());
    }
    Ok(svg)
}

/// A file whose bytes were fetched for the key, as an archive entry's are: there is no path on
/// disk to hand to Rune, so every raster is decoded here and an SVG goes to Rune as bytes.
fn embedded(bytes: &[u8], extension: &str, key: &Key) -> Decoded {
    if matches!(extension, "svg" | "svgz") {
        // An svgz is the SVG gzipped. The gzip magic is the tell, with or without the .svgz
        // name; plain bytes under an .svgz name are handed over as they are.
        if bytes.starts_with(&[0x1F, 0x8B]) {
            return match gunzip(bytes) {
                Ok(svg) => Decoded::Svg(svg),
                Err(err) => Decoded::Failed(format!("That SVGZ will not open: {err}")),
            };
        }
        return Decoded::Svg(bytes.to_vec());
    }
    if extension == "apk" {
        return apk::icon(bytes, key.pixels);
    }
    match extension {
        "avif" => return avif(bytes, key),
        "heic" | "heif" => return heic(bytes, key),
        _ => {}
    }
    match image::guess_format(bytes) {
        Ok(ImageFormat::Jpeg | ImageFormat::Png) => raster(bytes, key, false),
        Ok(format) if extra_raster(format) => raster(bytes, key, false),
        _ => Decoded::Failed("This file has no preview.".into()),
    }
}

/// AVIF also has no scaled decode: decode whole, then shrink. The decoder applies the
/// container's own transforms, so no EXIF orientation is read here.
fn avif(bytes: &[u8], key: &Key) -> Decoded {
    if let Err(err) = check_container_size(bytes) {
        return Decoded::Failed(err);
    }
    let image = avif_decode::Decoder::from_avif(bytes)
        .and_then(|decoder| decoder.to_image())
        .map_err(|err| err.to_string());
    match image {
        Ok(image) => match avif_rgba(image) {
            Ok((width, height, pixels)) => match shrink(width, height, pixels, key.pixels) {
                Ok((width, height, pixels)) => Decoded::Rgba {
                    width,
                    height,
                    pixels,
                },
                Err(err) => Decoded::Failed(err),
            },
            Err(err) => Decoded::Failed(err),
        },
        Err(err) => Decoded::Failed(err),
    }
}

/// AVIF hands back whatever layout the file carries; a preview is always RGBA.
fn avif_rgba(image: avif_decode::Image) -> Result<(u32, u32, Vec<u8>), String> {
    use avif_decode::Image;
    let (width, height) = avif_size(&image);
    check_dimensions(width, height)?;
    Ok(match image {
        Image::Rgba8(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| [p.r, p.g, p.b, p.a])
                .collect(),
        ),
        Image::Rgb8(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| [p.r, p.g, p.b, 255])
                .collect(),
        ),
        Image::Rgba16(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| {
                    [
                        (p.r >> 8) as u8,
                        (p.g >> 8) as u8,
                        (p.b >> 8) as u8,
                        (p.a >> 8) as u8,
                    ]
                })
                .collect(),
        ),
        Image::Rgb16(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| [(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8, 255])
                .collect(),
        ),
        Image::Gray8(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| [p.value(), p.value(), p.value(), 255])
                .collect(),
        ),
        Image::Gray16(image) => (
            width,
            height,
            image
                .buf()
                .iter()
                .flat_map(|p| {
                    let v = (p.value() >> 8) as u8;
                    [v, v, v, 255]
                })
                .collect(),
        ),
    })
}

fn avif_size(image: &avif_decode::Image) -> (u32, u32) {
    use avif_decode::Image;
    match image {
        Image::Rgba8(image) => (image.width() as u32, image.height() as u32),
        Image::Rgb8(image) => (image.width() as u32, image.height() as u32),
        Image::Rgba16(image) => (image.width() as u32, image.height() as u32),
        Image::Rgb16(image) => (image.width() as u32, image.height() as u32),
        Image::Gray8(image) => (image.width() as u32, image.height() as u32),
        Image::Gray16(image) => (image.width() as u32, image.height() as u32),
    }
}

/// HEIC/HEIF, decoded whole too. The decoder applies the container's orientation and converts
/// Display P3 to sRGB, so the result is drawn as it arrives.
fn heic(bytes: &[u8], key: &Key) -> Decoded {
    if let Err(err) = check_container_size(bytes) {
        return Decoded::Failed(err);
    }
    match heif_oxide::decode_bytes(bytes) {
        Ok(image) => {
            let (width, height) = (image.width, image.height);
            if let Err(err) = check_dimensions(width, height) {
                return Decoded::Failed(err);
            }
            match shrink(width, height, image.to_rgba8(), key.pixels) {
                Ok((width, height, pixels)) => Decoded::Rgba {
                    width,
                    height,
                    pixels,
                },
                Err(err) => Decoded::Failed(err),
            }
        }
        Err(err) => Decoded::Failed(err.to_string()),
    }
}

/// Refuse an image whose dimensions exceed the decoders' side or allocation limits.
fn check_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the picture has no size".into());
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("That picture is too large to preview.".into());
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("That picture is too large to preview.".into());
    }
    Ok(())
}

/// AVIF and HEIC are ISOBMFF containers whose `ispe` boxes declare each image's dimensions.
/// Neither decoder takes limits, so the declared dimensions are checked before decoding; a
/// file that declares none is refused rather than handed over unchecked.
fn check_container_size(bytes: &[u8]) -> Result<(), String> {
    let (width, height) =
        ispe_dimensions(bytes).ok_or("the picture does not declare its dimensions")?;
    check_dimensions(width, height)
}

fn ispe_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut largest = None;
    scan_boxes(bytes, &mut largest);
    largest
}

/// How deep container boxes are followed. A real file nests a handful of levels (meta, iprp,
/// ipco); a crafted one with thousands of tiny nested boxes must not run the stack out.
const MAX_BOX_DEPTH: u8 = 32;

fn scan_boxes(bytes: &[u8], largest: &mut Option<(u32, u32)>) {
    scan_boxes_at(bytes, largest, 0);
}

fn scan_boxes_at(bytes: &[u8], largest: &mut Option<(u32, u32)>, depth: u8) {
    if depth > MAX_BOX_DEPTH {
        return;
    }
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let size =
            u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as u64;
        let kind = &bytes[at + 4..at + 8];
        let (header, size) = match size {
            0 => (8usize, (bytes.len() - at) as u64),
            1 => {
                if at + 16 > bytes.len() {
                    break;
                }
                let large = u64::from_be_bytes([
                    bytes[at + 8],
                    bytes[at + 9],
                    bytes[at + 10],
                    bytes[at + 11],
                    bytes[at + 12],
                    bytes[at + 13],
                    bytes[at + 14],
                    bytes[at + 15],
                ]);
                (16usize, large)
            }
            size => (8usize, size),
        };
        if size < header as u64 {
            break;
        }
        let Ok(size) = usize::try_from(size) else {
            break;
        };
        let Some(end) = at.checked_add(size) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let body = &bytes[at + header..end];
        if kind == b"ispe"
            && let Some((width, height)) = ispe(body)
        {
            *largest = Some(match *largest {
                Some((w, h)) => (w.max(width), h.max(height)),
                None => (width, height),
            });
        }
        let skip = match kind {
            b"meta" => Some(4),
            b"stsd" => Some(8),
            b"iprp" | b"ipco" | b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => Some(0),
            _ => None,
        };
        if let Some(skip) = skip
            && let Some(children) = body.get(skip..)
        {
            scan_boxes_at(children, largest, depth + 1);
        }
        at = end;
    }
}

fn ispe(body: &[u8]) -> Option<(u32, u32)> {
    let width = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
    let height = u32::from_be_bytes(body.get(8..12)?.try_into().ok()?);
    Some((width, height))
}

/// The common rasters this app decodes for itself because Rune's cache cannot read them.
fn extra_raster(format: ImageFormat) -> bool {
    matches!(
        format,
        ImageFormat::Bmp
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Tiff
            | ImageFormat::Ico
    )
}

/// Decode a JPEG with the smallest DCT scale that still covers the preview, so a large photo
/// never becomes a full-resolution RGBA buffer. A picture too small for a half-size decode is
/// handed to Rune: decoding whole is faster in its decoder, and needs no rewrite.
fn jpeg<R>(reader: R, key: &Key) -> Decoded
where
    R: BufRead + Seek,
{
    match scaled_jpeg(reader, key.pixels) {
        Ok(Some((width, height, pixels))) => Decoded::Rgba {
            width,
            height,
            pixels,
        },
        Ok(None) => Decoded::ViaRune(key.path.clone()),
        Err(err) => Decoded::Failed(err),
    }
}

fn scaled_jpeg<R>(mut reader: R, max: u32) -> Result<Option<(u32, u32, Vec<u8>)>, String>
where
    R: BufRead + Seek,
{
    use jpeg_decoder::PixelFormat;
    let orientation = orientation_of(&mut reader);
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|err| err.to_string())?;
    let mut decoder = jpeg_decoder::Decoder::new(reader);
    decoder.set_max_decoding_buffer_size(MAX_ALLOC as usize);
    decoder.read_info().map_err(|err| err.to_string())?;
    let info = decoder.info().ok_or("no JPEG header")?;
    if !matches!(info.pixel_format, PixelFormat::RGB24 | PixelFormat::L8) {
        return Err(format!(
            "unsupported JPEG pixel format {:?}",
            info.pixel_format
        ));
    }
    let format = info.pixel_format;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    // A DCT scale can shrink by 1/2, 1/4 or 1/8. Below twice the preview there is no scale that
    // still covers it, and decoding whole is slower here than in Rune's decoder, so hand it over.
    if width.max(height) < max.saturating_mul(2) {
        return Ok(None);
    }
    let (target_width, target_height) = fit(width, height, max);
    decoder
        .scale(target_width as u16, target_height as u16)
        .map_err(|err| err.to_string())?;
    let decoded = decoder.decode().map_err(|err| err.to_string())?;
    let info = decoder.info().ok_or("no JPEG header")?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let pixels = match format {
        PixelFormat::L8 => decoded.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        _ => decoded
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
    };
    finish(width, height, pixels, orientation, max).map(Some)
}

/// PNG, and the other rasters, have no scaled decode: inflate, then shrink before Rune builds
/// its mips. A PNG too small to gain from the resize goes to Rune untouched. An animated GIF or
/// WebP previews as its first frame, a TIFF as its first page, and an ICO as the size its
/// encoder picked.
fn raster(bytes: &[u8], key: &Key, hand_off_small: bool) -> Decoded {
    let reader = match ImageReader::new(Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => reader,
        Err(err) => return Decoded::Failed(err.to_string()),
    };
    raster_reader(reader, key, hand_off_small)
}

fn raster_reader<R>(reader: ImageReader<R>, key: &Key, hand_off_small: bool) -> Decoded
where
    R: BufRead + Seek,
{
    match scaled_raster(reader, key.pixels, hand_off_small) {
        Ok(Some((width, height, pixels))) => Decoded::Rgba {
            width,
            height,
            pixels,
        },
        Ok(None) => Decoded::ViaRune(key.path.clone()),
        Err(err) => Decoded::Failed(err),
    }
}

fn scaled_raster<R>(
    mut reader: ImageReader<R>,
    max: u32,
    hand_off_small: bool,
) -> Result<Option<(u32, u32, Vec<u8>)>, String>
where
    R: BufRead + Seek,
{
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(|err| err.to_string())?;
    let (width, height) = decoder.dimensions();
    // Under twice the preview a resize saves little; Rune's own path is at least as fast.
    if hand_off_small && width.max(height) < max.saturating_mul(2) {
        return Ok(None);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    limits
        .reserve(decoder.total_bytes())
        .map_err(|err| err.to_string())?;
    decoder.set_limits(limits).map_err(|err| err.to_string())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|err| err.to_string())?;
    image.apply_orientation(orientation);
    let (width, height) = (image.width(), image.height());
    shrink(width, height, image.into_rgba8().into_raw(), max).map(Some)
}

/// Shrink a decoded picture to the preview box, box-filtered, and hand back its RGBA.
pub(super) fn shrink(
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    max: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let image = RgbaImage::from_raw(width, height, pixels)
        .ok_or("decoded pixels do not match the image size")?;
    let image = DynamicImage::ImageRgba8(image);
    let image = if image.width() > max || image.height() > max {
        image.thumbnail(max, max)
    } else {
        image
    };
    let image = image.into_rgba8();
    Ok((image.width(), image.height(), image.into_raw()))
}

fn finish(
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    orientation: Orientation,
    max: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let image = RgbaImage::from_raw(width, height, pixels)
        .ok_or("decoded pixels do not match the image size")?;
    let mut image = DynamicImage::ImageRgba8(image);
    image.apply_orientation(orientation);
    if image.width() > max || image.height() > max {
        image = image.resize(max, max, image::imageops::FilterType::Triangle);
    }
    let image = image.into_rgba8();
    Ok((image.width(), image.height(), image.into_raw()))
}

/// The biggest box with the picture's aspect ratio that fits in `max` square.
fn fit(width: u32, height: u32, max: u32) -> (u32, u32) {
    let scale = (max as f64 / width.max(height).max(1) as f64).min(1.0);
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

/// EXIF orientation from the container's header only; the pixels still come from the scaled
/// JPEG decode, which does not read EXIF itself.
fn orientation_of<R>(reader: &mut R) -> Orientation
where
    R: BufRead + Seek,
{
    ImageReader::new(&mut *reader)
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .and_then(|mut decoder| decoder.orientation().ok())
        .unwrap_or(Orientation::NoTransforms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((8 + body.len()) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn ispe_box(width: u32, height: u32) -> Vec<u8> {
        let mut body = vec![0u8; 4];
        body.extend_from_slice(&width.to_be_bytes());
        body.extend_from_slice(&height.to_be_bytes());
        boxed(b"ispe", &body)
    }

    fn container(width: u32, height: u32) -> Vec<u8> {
        let ipco = boxed(b"ipco", &ispe_box(width, height));
        let iprp = boxed(b"iprp", &ipco);
        let mut meta_body = vec![0u8; 4];
        meta_body.extend_from_slice(&iprp);
        boxed(b"meta", &meta_body)
    }

    #[test]
    fn ispe_dimensions_are_read_from_nested_meta_boxes() {
        assert_eq!(ispe_dimensions(&container(64, 48)), Some((64, 48)));
    }

    #[test]
    fn oversized_declared_dimensions_are_refused_before_decode() {
        assert!(check_container_size(&container(MAX_SIDE + 1, 1)).is_err());
        assert!(check_container_size(&container(1, MAX_SIDE + 1)).is_err());
        assert!(check_container_size(&boxed(b"ftyp", b"avif")).is_err());
    }

    fn nested(mut inner: Vec<u8>, depth: usize) -> Vec<u8> {
        for _ in 0..depth {
            inner = boxed(b"ipco", &inner);
        }
        inner
    }

    #[test]
    fn nesting_past_the_depth_cap_is_not_followed() {
        let shallow = nested(ispe_box(64, 48), MAX_BOX_DEPTH as usize);
        assert_eq!(ispe_dimensions(&shallow), Some((64, 48)));
        let deep = nested(ispe_box(64, 48), MAX_BOX_DEPTH as usize + 1);
        assert_eq!(
            ispe_dimensions(&deep),
            None,
            "a pathologically nested container stops at the cap"
        );
    }
}
