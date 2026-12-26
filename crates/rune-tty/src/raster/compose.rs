use crate::grid::{Frame, ImageLayer, Line, Placement};

use super::atlas::Atlas;
use super::image::{Canvas, paint_image};
use super::paint::{Surface, glyph_size, paint_line};
use super::{Cache, Palette, TEXT_WORKER_PIXELS, band_line, worker_count};

pub(super) struct Raster {
    atlas: Atlas,
}

fn paint_image_bands(
    rgba: &mut [u8],
    canvas: Canvas,
    frame: &Frame,
    bands: &[usize],
    bg: [u8; 3],
    above: bool,
) {
    for &band in bands {
        let top = band as i32 * canvas.line_px as i32;
        let bottom = top + canvas.line_px as i32;
        for placement in frame
            .images
            .iter()
            .filter(|placement| (placement.layer == ImageLayer::AboveText) == above)
        {
            paint_image(rgba, canvas, placement, bg, (top, bottom));
        }
    }
}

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

fn paint_band(
    atlas: &Atlas,
    pixels: &mut [u8],
    width: u32,
    line_px: u32,
    cell_px: u32,
    palette: Palette,
    line: &Line,
) {
    let mut surface = Surface::new(pixels, width, line_px, palette.bg);
    paint_line(atlas, &mut surface, line, cell_px, line_px, palette);
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) cell_px: u32,
    pub(super) line_px: u32,
    pub(super) scale: f32,
}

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

    pub(super) fn trim_atlas(&mut self) {
        self.atlas.clear_if_over_cap();
    }

    #[cfg(test)]
    pub(super) fn atlas_cache_sizes(&self) -> (usize, usize, usize, usize) {
        let (_, slots, images, placed, _, _, _) = self.atlas.cache_sizes();
        (slots, self.atlas.shaped_clusters(), placed, images)
    }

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
        let width = u32::from(frame.cols) * cell_px;
        let height = (u32::from(frame.rows) + 2) * line_px;
        if width == 0 || height == 0 {
            return None;
        }
        let mut rgba = vec![0u8; (width * height * 4) as usize];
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
        if pass.full {
            for placement in frame
                .images
                .iter()
                .filter(|placement| placement.layer != ImageLayer::AboveText)
            {
                paint_image(rgba, canvas, placement, pass.palette.bg, (0, height as i32));
            }
        } else {
            paint_image_bands(rgba, canvas, frame, pass.bands, pass.palette.bg, false);
        }
        let size = glyph_size(line_px);
        self.atlas.preload(frame, size, pass.bands);
        let atlas = &self.atlas;
        let row_bytes = width as usize * 4 * line_px as usize;
        let pixels = pass.bands.len() as u64 * u64::from(width) * u64::from(line_px);
        let workers = worker_count(pixels, TEXT_WORKER_PIXELS, pass.bands.len());
        if workers <= 1 {
            for &band in pass.bands {
                let Some(line) = band_line(frame, band) else {
                    continue;
                };
                let at = band * row_bytes;
                paint_band(
                    atlas,
                    &mut rgba[at..at + row_bytes],
                    width,
                    line_px,
                    cell_px,
                    pass.palette,
                    line,
                );
            }
        } else {
            let bands = pass.bands;
            let palette = pass.palette;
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
                            paint_band(atlas, pixels, width, line_px, cell_px, palette, line);
                        }
                    });
                }
            });
        }
        if pass.full {
            for placement in frame
                .images
                .iter()
                .filter(|placement| placement.layer == ImageLayer::AboveText)
            {
                paint_image(rgba, canvas, placement, pass.palette.bg, (0, height as i32));
            }
        } else {
            paint_image_bands(rgba, canvas, frame, pass.bands, pass.palette.bg, true);
        }
    }
}

impl Cache {
    pub(super) fn restore_rgba(&mut self) -> bool {
        let len = (self.width * self.height * 4) as usize;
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
