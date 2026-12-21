//! The terminal grid as one streamed RGBA image instead of one text element per row and one
//! rectangle per background run. Cells are composited on the CPU from a glyph atlas and handed
//! to Rune as a [`Pixels`] buffer, which it uploads by dirty rows.
//!
//! It is the native renderer. The text-row renderer is a build-time fallback
//! (`--features text-renderer`) and the only one on the web, so a gap here does not reach the
//! default build. The image always carries one blank overscan row above and below the viewport,
//! which is what lets a fractional scroll show the next row entering at the edge instead of a
//! strip of background.
//!
//! A wide character is one glyph over two columns: the row carries which columns those are
//! ([`Line::wide`](crate::grid::Line::wide)), so the glyph after it starts in its own cell
//! rather than in the one the wide glyph also covers.
//!
//! The image is kept between frames: a row whose [`Line`] did not change keeps the pixels it was
//! painted with, so an echo or a fractional scroll costs the bands that actually changed instead
//! of the whole screen. The cursor is not part of it — the view draws that over the image — so
//! its blink and its moves cost no upload at all.

mod atlas;
mod compose;
mod image;
mod paint;

#[cfg(test)]
mod perf;
#[cfg(test)]
mod tests;

#[cfg(test)]
use std::cell::RefCell;

use rune::Pixels;
use rune::color::srgb_encode;

use crate::grid::{Frame, Line, Placement};

use compose::{Geometry, Pass, Raster, band_rects, placement_bands};

const TEXT_WORKER_PIXELS: u64 = 2_000_000;
const IMAGE_WORKER_PIXELS: u64 = 300_000;

pub(super) fn worker_count(pixels: u64, min_pixels: u64, max_workers: usize) -> usize {
    if pixels < min_pixels {
        return 1;
    }
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .min(max_workers)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: [u8; 3],
    pub selection: [u8; 3],
    /// The wash under a search match, stronger on the one the search is on.
    pub search: [u8; 3],
}

/// A colour as sRGB bytes, the way the texture holds pixels.
pub fn rgb(color: rune::Color) -> [u8; 3] {
    let byte = |value: f32| (srgb_encode(value) * 255.0).round().clamp(0.0, 255.0) as u8;
    [byte(color.r), byte(color.g), byte(color.b)]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    cols: u16,
    rows: u16,
    cell_px: u32,
    line_px: u32,
    palette: Palette,
}

pub(crate) struct Cache {
    raster: Raster,
    pixels: Pixels,
    rgba: Vec<u8>,
    rgba_current: bool,
    width: u32,
    height: u32,
    drawn: Option<Stamp>,
    rows: Vec<Line>,
    lead: Option<Line>,
    trail: Option<Line>,
    placements: Vec<Placement>,
    generation: u64,
    face: u64,
}

impl Cache {
    fn new(face: u64) -> Cache {
        Cache {
            raster: Raster::new(),
            pixels: Pixels::new(),
            rgba: Vec::new(),
            rgba_current: false,
            width: 0,
            height: 0,
            drawn: None,
            rows: Vec::new(),
            lead: None,
            trail: None,
            placements: Vec::new(),
            generation: 0,
            face,
        }
    }

    fn reset(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        let len = (width * height * 4) as usize;
        if self.rgba.len() == len {
            self.rgba.fill(0);
        } else {
            self.rgba = vec![0u8; len];
        }
    }
}

impl Cache {
    fn compose(
        &mut self,
        frame: &Frame,
        cell: f32,
        line: f32,
        scale: f32,
        palette: Palette,
    ) -> Option<Pixels> {
        if frame.cols == 0 || frame.rows == 0 {
            return None;
        }
        let face = crate::fonts::generation();
        if self.face != face {
            *self = Cache::new(face);
        }
        let cache = self;
        let cell_px = (cell * scale).round().max(1.0) as u32;
        let line_px = (line * scale).round().max(1.0) as u32;
        let width = u32::from(frame.cols) * cell_px;
        let height = (u32::from(frame.rows) + 2) * line_px;
        if width == 0 || height == 0 {
            return None;
        }
        let stamp = Stamp {
            cols: frame.cols,
            rows: frame.rows,
            cell_px,
            line_px,
            palette,
        };
        let geometry_same = cache.drawn == Some(stamp)
            && cache.width == width
            && cache.height == height
            && cache.rows.len() == usize::from(frame.rows);
        let placements_same = same_placements(&cache.placements, &frame.images);
        let has_images = !frame.images.is_empty() || !cache.placements.is_empty();
        let settled = geometry_same && frame.generation > 0 && cache.generation == frame.generation;
        let full = !geometry_same;
        let bands_total = usize::from(frame.rows) + 2;
        let row_bytes = width as usize * line_px as usize * 4;
        let mut bands: Vec<usize> = Vec::new();
        let mut shifted = false;
        if full {
            cache.reset(width, height);
            bands.extend(0..bands_total);
        } else if !settled {
            for (index, line) in frame.lines.iter().enumerate() {
                if cache.rows.get(index) != Some(line) {
                    bands.push(index + 1);
                }
            }
            if cache.lead.as_ref() != frame.lead.as_ref() {
                bands.push(0);
            }
            if cache.trail.as_ref() != frame.trail.as_ref() {
                bands.push(bands_total - 1);
            }
            shifted = step_scroll(cache, frame, &mut bands, bands_total, row_bytes, has_images);
        }
        if !full && !placements_same {
            placement_bands(&cache.placements, scale, width, height, line_px, &mut bands);
            placement_bands(&frame.images, scale, width, height, line_px, &mut bands);
            bands.sort_unstable();
            bands.dedup();
        }
        if bands.is_empty() {
            if !placements_same {
                cache.placements.clone_from(&frame.images);
            }
            cache.generation = frame.generation;
            return Some(cache.pixels.clone());
        }
        if !full {
            for &band in &bands {
                let at = band * row_bytes;
                if let Some(band) = cache.rgba.get_mut(at..at + row_bytes) {
                    band.fill(0);
                }
            }
        }
        let geometry = Geometry {
            width,
            height,
            cell_px,
            line_px,
            scale,
        };
        cache.raster.trim_atlas();
        cache.raster.paint(
            frame,
            geometry,
            Pass {
                palette,
                bands: &bands,
                full,
            },
            &mut cache.rgba,
        );
        for (index, line) in frame.lines.iter().enumerate() {
            match cache.rows.get_mut(index) {
                Some(slot) if slot == line => {}
                Some(slot) => slot.clone_from(line),
                None => cache.rows.push(line.clone()),
            }
        }
        cache.rows.truncate(frame.lines.len());
        if cache.lead.as_ref() != frame.lead.as_ref() {
            cache.lead.clone_from(&frame.lead);
        }
        if cache.trail.as_ref() != frame.trail.as_ref() {
            cache.trail.clone_from(&frame.trail);
        }
        cache.placements.clone_from(&frame.images);
        cache.drawn = Some(stamp);
        cache.generation = frame.generation;
        if full {
            let mut spare = cache
                .pixels
                .replace(width, height, std::mem::take(&mut cache.rgba));
            spare.resize((width * height * 4) as usize, 0);
            cache.rgba = spare;
            cache.rgba_current = false;
        } else {
            bands.sort_unstable();
            let rects = band_rects(&bands, shifted, width, height, line_px);
            cache
                .pixels
                .update_rects(width, height, &cache.rgba, &rects);
        }
        Some(cache.pixels.clone())
    }
}

impl crate::Terminal {
    /// The grid as the image this terminal streams. The cache is the terminal's own, so every
    /// pane on screen holds its own [`Pixels`] instead of taking turns writing one.
    pub fn picture(&self, scale: f32, palette: Palette) -> Option<Pixels> {
        let mut slot = self.raster.borrow_mut();
        let cache = slot.get_or_insert_with(|| Cache::new(crate::fonts::generation()));
        cache.compose(&self.frame, self.cell, self.line, scale, palette)
    }
}

#[cfg(test)]
fn picture(frame: &Frame, cell: f32, line: f32, scale: f32, palette: Palette) -> Option<Pixels> {
    TEST.with(|slot| {
        let mut slot = slot.borrow_mut();
        let cache = slot.get_or_insert_with(|| Cache::new(crate::fonts::generation()));
        cache.compose(frame, cell, line, scale, palette)
    })
}

#[cfg(test)]
thread_local! {
    static TEST: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

#[cfg(test)]
fn streamed_for_test() -> Vec<u8> {
    TEST.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|cache| {
                cache
                    .pixels
                    .with_rgba(|_, _, bytes| bytes.to_vec())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    })
}

#[cfg(test)]
fn atlas_cache_sizes_for_test() -> (usize, usize, usize, usize) {
    TEST.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|cache| cache.raster.atlas_cache_sizes())
            .unwrap_or_default()
    })
}

fn same_placements(old: &[Placement], new: &[Placement]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(was, now)| {
            was.image == now.image
                && was.layer == now.layer
                && was.z == now.z
                && was.x == now.x
                && was.y == now.y
                && was.w == now.w
                && was.h == now.h
                && was.source == now.source
                && std::sync::Arc::ptr_eq(&was.data, &now.data)
        })
}

fn band_line(frame: &Frame, band: usize) -> Option<&Line> {
    if band == 0 {
        frame.lead.as_ref()
    } else if band <= usize::from(frame.rows) {
        frame.lines.get(band - 1)
    } else {
        frame.trail.as_ref()
    }
}

fn step_scroll(
    cache: &mut Cache,
    frame: &Frame,
    bands: &mut Vec<usize>,
    bands_total: usize,
    row_bytes: usize,
    has_images: bool,
) -> bool {
    if has_images || bands.len() * 2 <= bands_total {
        return false;
    }
    let Some((step, paints)) = stepped(cache, frame, bands_total) else {
        return false;
    };
    if paints.len() + 2 >= bands_total || !cache.restore_rgba() {
        return false;
    }
    shift_pixels(&mut cache.rgba, row_bytes, bands_total, step);
    *bands = paints;
    true
}

fn stepped(cache: &Cache, frame: &Frame, total: usize) -> Option<(isize, Vec<usize>)> {
    const MAX_STEP: isize = 8;
    let last = total as isize;
    let old = |band: isize| -> Option<&Line> {
        if band < 0 || band >= last {
            return None;
        }
        let band = band as usize;
        if band == 0 {
            cache.lead.as_ref()
        } else if band + 1 == total {
            cache.trail.as_ref()
        } else {
            cache.rows.get(band - 1)
        }
    };
    let new = |band: usize| -> Option<&Line> { band_line(frame, band) };
    for step in (1..=MAX_STEP).flat_map(|step| [step, -step]) {
        if step.abs() >= last {
            continue;
        }
        let mut paints = Vec::new();
        for band in 0..total {
            let source = band as isize - step;
            let same = source >= 0
                && source < last
                && match (old(source), new(band)) {
                    (None, None) => true,
                    (Some(was), Some(now)) => was == now,
                    _ => false,
                };
            if !same {
                paints.push(band);
            }
        }
        if paints.len() as isize <= step.abs() + 2 {
            return Some((step, paints));
        }
    }
    None
}

fn shift_pixels(rgba: &mut [u8], row_bytes: usize, total: usize, step: isize) {
    if step > 0 {
        let step = step as usize;
        rgba.copy_within(0..(total - step) * row_bytes, step * row_bytes);
    } else {
        let step = (-step) as usize;
        rgba.copy_within(step * row_bytes..total * row_bytes, 0);
    }
}
