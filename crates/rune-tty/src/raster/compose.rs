//! One paint pass over the grid's image: the kitty placements under and over the text, and the
//! rows of the bands that changed, on this thread or split across the cores. The cache in the
//! parent module decides which bands a frame needs; this module only turns a pass into pixels.

use crate::grid::{Frame, ImageLayer, Line, Placement};

use super::atlas::Atlas;
use super::image::{Canvas, paint_image};
use super::paint::{Surface, glyph_size, paint_background, paint_text};
use super::{Cache, Palette, band_line};

pub(super) struct Raster {
    atlas: Atlas,
}

/// Composites every placement on one layer into the bands being painted again, and only those
/// rows: an unchanged video frame under a changed overlay band costs that band.
fn paint_image_bands(
    rgba: &mut [u8],
    canvas: Canvas,
    frame: &Frame,
    bands: &[usize],
    bg: [u8; 3],
    layer: ImageLayer,
) {
    for &band in bands {
        let top = band as i32 * canvas.line_px as i32;
        let bottom = top + canvas.line_px as i32;
        for placement in frame
            .images
            .iter()
            .filter(|placement| placement.layer == layer)
        {
            paint_image(rgba, canvas, placement, bg, (top, bottom));
        }
    }
}

/// The bands these placements cover, mirroring `paint_image`'s clipping: the overscan row
/// shifts them down one band, and a placement wholly outside the image covers no band.
pub(super) fn placement_bands(
    placements: &[Placement],
    scale: f32,
    width: u32,
    height: u32,
    line_px: u32,
    bands: &mut Vec<usize>,
) {
    let line_px = line_px as i32;
    for placement in placements {
        if placement.data.width == 0 || placement.data.height == 0 {
            continue;
        }
        let x0 = (placement.x * scale).round() as i32;
        let w = (placement.w * scale).round().max(1.0) as i32;
        if x0.max(0) >= (x0 + w).min(width as i32) {
            continue;
        }
        let y0 = (placement.y * scale).round() as i32 + line_px;
        let h = (placement.h * scale).round().max(1.0) as i32;
        let start = y0.max(0);
        let end = (y0 + h).min(height as i32);
        if start < end {
            let first = (start / line_px) as usize;
            let last = ((end - 1) / line_px) as usize;
            bands.extend(first..=last);
        }
    }
}

/// Which half of a row a paint pass draws: the backgrounds, or the text over them.
#[derive(Clone, Copy)]
enum Phase {
    Background,
    Text,
}

/// The geometry and palette a row is painted with.
#[derive(Clone, Copy)]
struct RowPaint {
    width: u32,
    cell_px: u32,
    line_px: u32,
    palette: Palette,
}

/// Paints one band: one row of the image and the line that belongs on it.
fn paint_band(atlas: &Atlas, pixels: &mut [u8], row: RowPaint, line: &Line, phase: Phase) {
    let mut surface = Surface::new(pixels, row.width, row.line_px, row.palette.bg);
    match phase {
        Phase::Background => {
            paint_background(&mut surface, line, row.cell_px, row.line_px, row.palette)
        }
        Phase::Text => paint_text(
            atlas,
            &mut surface,
            line,
            row.cell_px,
            row.line_px,
            row.palette,
        ),
    }
}

/// Paints `bands` of the frame in one phase, on this thread or split across the cores.
fn paint_rows(
    atlas: &Atlas,
    rgba: &mut [u8],
    frame: &Frame,
    bands: &[usize],
    row: RowPaint,
    workers: usize,
    phase: Phase,
) {
    let row_bytes = row.width as usize * 4 * row.line_px as usize;
    if workers <= 1 {
        for &band in bands {
            let Some(line) = band_line(frame, band) else {
                continue;
            };
            let at = band * row_bytes;
            paint_band(atlas, &mut rgba[at..at + row_bytes], row, line, phase);
        }
        return;
    }
    let per = (usize::from(frame.rows) + 2).div_ceil(workers);
    std::thread::scope(|scope| {
        for (index, pixels) in rgba.chunks_mut(per * row_bytes).enumerate() {
            let first = index * per;
            scope.spawn(move || {
                for (offset, pixels) in pixels.chunks_mut(row_bytes).enumerate() {
                    let band = first + offset;
                    if !bands.contains(&band) {
                        continue;
                    }
                    let Some(line) = band_line(frame, band) else {
                        continue;
                    };
                    paint_band(atlas, pixels, row, line, phase);
                }
            });
        }
    });
}

/// The pixel geometry one image is painted at.
#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) cell_px: u32,
    pub(super) line_px: u32,
    pub(super) scale: f32,
}

/// What one paint pass covers: every band, or only the bands that changed.
pub(super) struct Pass<'a> {
    pub(super) palette: Palette,
    pub(super) bands: &'a [usize],
    pub(super) full: bool,
}

impl Raster {
    pub(super) fn new() -> Raster {
        Raster {
            atlas: Atlas::new(),
        }
    }

    /// Bounds the atlas's caches at a frame boundary, before [`Raster::paint`] preloads the
    /// bands being painted (see `Atlas::clear_if_over_cap`).
    pub(super) fn trim_atlas(&mut self) {
        self.atlas.clear_if_over_cap();
    }

    /// Atlas cache sizes, for the ignored cold-clusters bench: glyph slots held,
    /// shaped clusters remembered, placed clusters and rasterized images. The slots,
    /// placed and images come from [`Atlas::cache_sizes`], whose longer tuple the
    /// many-sizes bench reads; shapes are reported separately there.
    #[cfg(test)]
    pub(super) fn atlas_cache_sizes(&self) -> (usize, usize, usize, usize) {
        let (_, slots, images, placed, _, _, _) = self.atlas.cache_sizes();
        (slots, self.atlas.shaped_clusters(), placed, images)
    }

    /// Composes the whole frame into a fresh image, for a test that reads the pixels back.
    #[cfg(test)]
    pub(super) fn compose(
        &mut self,
        frame: &Frame,
        cell: f32,
        line: f32,
        scale: f32,
        palette: Palette,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let cell_px = (cell * scale).round().max(1.0) as u32;
        let line_px = (line * scale).round().max(1.0) as u32;
        let width = u32::from(frame.cols).checked_mul(cell_px)?;
        let height = (u32::from(frame.rows) + 2).checked_mul(line_px)?;
        if width == 0 || height == 0 {
            return None;
        }
        let mut rgba = vec![0u8; super::image_bytes(width, height)?];
        let bands: Vec<usize> = (0..usize::from(frame.rows) + 2).collect();
        self.paint(
            frame,
            Geometry {
                width,
                height,
                cell_px,
                line_px,
                scale,
            },
            Pass {
                palette,
                bands: &bands,
                full: true,
            },
            &mut rgba,
        );
        Some((width, height, rgba))
    }

    /// Paints `pass.bands` of the frame into `rgba`, which holds the whole image: untouched
    /// bands keep the pixels they were painted with.
    pub(super) fn paint(&mut self, frame: &Frame, geometry: Geometry, pass: Pass, rgba: &mut [u8]) {
        let Geometry {
            width,
            height,
            cell_px,
            line_px,
            scale,
        } = geometry;
        let canvas = Canvas {
            width,
            height,
            scale,
            line_px,
        };
        let paint_images = |rgba: &mut [u8], layer: ImageLayer| {
            if pass.full {
                for placement in frame
                    .images
                    .iter()
                    .filter(|placement| placement.layer == layer)
                {
                    paint_image(rgba, canvas, placement, pass.palette.bg, (0, height as i32));
                }
            } else {
                paint_image_bands(rgba, canvas, frame, pass.bands, pass.palette.bg, layer);
            }
        };
        // The images a program placed go under the text when their z-index says so: under the
        // cell backgrounds for the smallest values, over the backgrounds and under the glyphs
        // for the other negatives. Painting them in that order is what keeps text over an image
        // readable, and it is the order Ghostty's own renderer uses.
        paint_images(rgba, ImageLayer::BelowBackground);
        let size = glyph_size(line_px);
        self.atlas.preload(frame, size, pass.bands);
        let atlas = &self.atlas;
        // Spawning a thread costs more than painting a band of a pane-sized grid. On an eight-core
        // machine a 140x14 pane at 2x paints a whole screen in 0.51 ms on one thread and 0.79 ms
        // on eight, because the spawns and the joins outweigh the pixels; a fullscreened 274x72
        // grid still comes out ahead with workers (26.8 ms against 33.7 ms). The two cross at
        // about two megapixels, which is what this counts, so a pane's rows stay on this thread.
        let pixels = pass.bands.len() as u64 * u64::from(width) * u64::from(line_px);
        let workers = if pixels < 2_000_000 {
            1
        } else {
            std::thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(1)
                .min(pass.bands.len())
        };
        let row = RowPaint {
            width,
            cell_px,
            line_px,
            palette: pass.palette,
        };
        paint_rows(
            atlas,
            rgba,
            frame,
            pass.bands,
            row,
            workers,
            Phase::Background,
        );
        paint_images(rgba, ImageLayer::BelowText);
        paint_rows(atlas, rgba, frame, pass.bands, row, workers, Phase::Text);
        // A placement above the text is drawn last, over the glyphs, which is where a plain
        // `a=T` image lands.
        paint_images(rgba, ImageLayer::AboveText);
    }
}

impl Cache {
    /// Copies the image `pixels` holds back into the retained buffer, for a stepped scroll:
    /// shifting the pixels is only right when the buffer holds the whole image, which a whole
    /// compose's recycled spare does not. `false` when there is nothing to copy back, so the
    /// caller diffs band by band instead.
    pub(super) fn restore_rgba(&mut self) -> bool {
        let Some(len) = super::image_bytes(self.width, self.height) else {
            return false;
        };
        if self.rgba_current && self.rgba.len() == len {
            return true;
        }
        if self.pixels.size() != (self.width, self.height) {
            return false;
        }
        let mut rgba = std::mem::take(&mut self.rgba);
        rgba.resize(len, 0);
        let copied = self
            .pixels
            .with_rgba(|_, _, bytes| {
                if bytes.len() == rgba.len() {
                    rgba.copy_from_slice(bytes);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        self.rgba = rgba;
        self.rgba_current = copied;
        copied
    }
}

/// The rects a partial paint copies out of the retained buffer into the streamed image:
/// one per contiguous run of the sorted, non-empty `bands`, or the whole image after a
/// stepped scroll shifted every band of the buffer.
pub(super) fn band_rects(
    bands: &[usize],
    shifted: bool,
    width: u32,
    height: u32,
    line_px: u32,
) -> Vec<[u32; 4]> {
    if shifted {
        return vec![[0, 0, width, height]];
    }
    let mut rects = Vec::new();
    let mut first = bands[0];
    let mut band = bands[0];
    for &next in &bands[1..] {
        if next == band + 1 {
            band = next;
        } else {
            rects.push([
                0,
                first as u32 * line_px,
                width,
                (band + 1 - first) as u32 * line_px,
            ]);
            first = next;
            band = next;
        }
    }
    rects.push([
        0,
        first as u32 * line_px,
        width,
        (band + 1 - first) as u32 * line_px,
    ]);
    rects
}
