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

use crate::grid::{Frame, Line, Placement};

use compose::{
    Geometry, Pass, Raster, band_rects, changed_columns, columns_px, placement_band_spans,
    union_span,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: [u8; 3],
    pub selection: [u8; 3],
    /// The wash under a search match, stronger on the one the search is on.
    pub search: [u8; 3],
}

/// A colour as sRGB bytes, the way the texture holds pixels.
pub fn rgb(color: rune::Color) -> [u8; 3] {
    let color = crate::rgb(color);
    [color.r, color.g, color.b]
}

/// What the cached image was made in. A view build that changed nothing about the grid (a moved
/// element, a hover underline) leaves all of this equal and reuses the pixels.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    cols: u16,
    rows: u16,
    cell_px: u32,
    line_px: u32,
    palette: Palette,
}

/// The raster and the image it last produced, which the pane streams until the grid changes.
///
/// One per terminal: the diff below is against the rows this cache painted, so a window holding
/// several panes must not share it.
pub(crate) struct Cache {
    raster: Raster,
    pixels: Pixels,
    /// The pixels of the image last handed to [`Pixels`], kept so the rows that did not change
    /// keep theirs: only the bands that changed are painted again.
    rgba: Vec<u8>,
    /// Whether `rgba` holds the image `pixels` holds. A whole compose hands its buffer to
    /// `pixels` and recycles the one `pixels` gives back, whose bands are the previous image's,
    /// so only the repainted bands are fresh then: a stepped scroll restores the buffer from
    /// `pixels` before shifting it, or it would move the previous image's bands.
    rgba_current: bool,
    width: u32,
    height: u32,
    /// The geometry and palette the pixels are in. `None` until an image is drawn.
    drawn: Option<Stamp>,
    /// The rows as the image holds them, for telling which ones changed.
    rows: Vec<Line>,
    lead: Option<Line>,
    trail: Option<Line>,
    /// The kitty graphics placements the image holds. A frame carrying these same images leaves
    /// them in the pixels; a changed one repaints only the bands its old and new boxes cover.
    placements: Vec<Placement>,
    /// The frame's generation the image was painted at: the engine bumps it on every readback,
    /// so an equal one means no row can have changed since.
    generation: u64,
    /// The font generation the atlas was built in. The Nerd Font fallback is found on a thread
    /// while the window is already drawing, so a cache built before it landed is rebuilt once
    /// with the face, rather than keeping the bundled one for the session.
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

    /// Sizes the buffer to a whole image, zeroed. A frame that is not the same size as the last
    /// one, or is painted in another palette, is composed whole, so nothing of the old image may
    /// survive in it.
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
    /// The visible grid as an RGBA image, at device pixels, with one overscan row above and
    /// below. Its top is one row above the viewport: the view hangs it there and lets the clip
    /// cut it. `None` until a font and a size are known.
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
        // A frame with fewer lines than rows leaves the missing bands transparent; compose it
        // whole so a row removed since an overfilled frame does not survive in the cached image.
        let geometry_same = cache.drawn == Some(stamp)
            && cache.rows.len() == usize::from(frame.rows)
            && frame.lines.len() >= usize::from(frame.rows);
        // A placement that did not move and whose pixels did not change is already in the image.
        // The engine keeps one `Arc` per image generation, so comparing pointers tells a new
        // frame from the one already composited; a changed one repaints only the bands its old
        // and new boxes cover, below.
        let placements_same = same_placements(&cache.placements, &frame.images);
        let has_images = !frame.images.is_empty() || !cache.placements.is_empty();
        // An equal generation says this is the frame the image was painted from: the engine
        // bumps it on every readback, so no row can have changed. A test's composed frame has
        // generation zero and is always diffed.
        let settled = geometry_same && frame.generation > 0 && cache.generation == frame.generation;
        // Only a geometry or palette change is painted whole.
        let full = !geometry_same;
        let bands_total = usize::from(frame.rows) + 2;
        let row_bytes = width as usize * line_px as usize * 4;
        let mut bands: Vec<usize> = Vec::new();
        // The columns each band repaints: the upload copies no more than these.
        let mut spans: Vec<Option<(u32, u32)>> = vec![None; bands_total];
        let span_of = |old: Option<&Line>, new: Option<&Line>| {
            columns_px(changed_columns(old, new, frame.cols), cell_px, width)
        };
        let mut shifted = false;
        if full {
            cache.reset(width, height);
            bands.extend(0..bands_total);
        } else if !settled {
            for (index, line) in frame.lines.iter().take(usize::from(frame.rows)).enumerate() {
                if cache.rows.get(index) != Some(line) {
                    bands.push(index + 1);
                    let span = span_of(cache.rows.get(index), Some(line));
                    union_span(&mut spans, index + 1, span);
                }
            }
            if cache.lead.as_ref() != frame.lead.as_ref() {
                bands.push(0);
                let span = span_of(cache.lead.as_ref(), frame.lead.as_ref());
                union_span(&mut spans, 0, span);
            }
            if cache.trail.as_ref() != frame.trail.as_ref() {
                bands.push(bands_total - 1);
                let span = span_of(cache.trail.as_ref(), frame.trail.as_ref());
                union_span(&mut spans, bands_total - 1, span);
            }
            // A viewport that stepped by whole rows still shows the rows it was showing, one
            // band over: the pixels move with it and only sourceless bands are painted, which
            // is what a scroll costs instead of the whole grid. A placement is anchored to
            // the viewport, so a frame carrying one is diffed band by band instead. The
            // retained buffer is restored from the streamed image first when a whole compose
            // handed its buffer over, or the shift would move the previous image's bands.
            if !has_images
                && bands.len() * 2 > bands_total
                && let Some((step, paints)) = stepped(cache, frame, bands_total)
                && paints.len() + 2 < bands_total
                && cache.restore_rgba()
            {
                shift_pixels(&mut cache.rgba, row_bytes, bands_total, step);
                bands = paints;
                shifted = true;
            }
        }
        if !full && !placements_same {
            // A changed placement repaints the bands its old and new boxes cover, widened to
            // their union; offscreen boxes cover none, and these bands never shift.
            for placements in [&cache.placements, &frame.images] {
                for (band, x0, x1) in
                    placement_band_spans(placements, scale, width, height, line_px)
                {
                    bands.push(band);
                    union_span(&mut spans, band, (x0, x1));
                }
            }
            bands.sort_unstable();
            bands.dedup();
        }
        if bands.is_empty() {
            // Even when nothing is painted (an offscreen placement), remember the placements
            // the image now holds, or every later frame would re-diff this change.
            if !placements_same {
                cache.placements.clone_from(&frame.images);
            }
            cache.generation = frame.generation;
            return Some(cache.pixels.clone());
        }
        if !full {
            // A repainted band starts from nothing, the way the whole image does: the pane's fill
            // shows through wherever no glyph, wash or background wrote a pixel.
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
        // Past its cap the atlas drops every cache here, at the frame boundary and before the
        // preload inside `paint` rebuilds what these bands need (see `Atlas::clear_if_over_cap`).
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
        // Remember what was painted, so the next frame can tell its rows from these. Only the
        // rows that changed are cloned: the rest are already the line this frame carries, and
        // an echo that rewrote one row should not copy the whole screen's text and allocations.
        let rows = usize::from(frame.rows).min(frame.lines.len());
        for (index, line) in frame.lines.iter().take(rows).enumerate() {
            match cache.rows.get_mut(index) {
                Some(slot) if slot == line => {}
                Some(slot) => slot.clone_from(line),
                None => cache.rows.push(line.clone()),
            }
        }
        cache.rows.truncate(rows);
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
            // Hand the painted buffer to the image and take back the one it held, sized for
            // the next compose, and the spare keeps its allocation. Its bands are the previous
            // image's, so the retained buffer is not the diff master until a stepped scroll
            // restores it; a partial repaint zeroes its bands before painting them.
            let mut spare = cache
                .pixels
                .replace(width, height, std::mem::take(&mut cache.rgba));
            spare.resize((width * height * 4) as usize, 0);
            cache.rgba = spare;
            cache.rgba_current = false;
        } else {
            // Only the bands painted again are copied into the streamed image: the retained
            // buffer is the source. A stepped scroll shifted every band, so it copies all.
            bands.sort_unstable();
            bands.dedup();
            let band_spans: Vec<(u32, u32)> = bands
                .iter()
                .map(|&band| spans.get(band).copied().flatten().unwrap_or((0, width)))
                .collect();
            let rects = band_rects(&bands, &band_spans, shifted, width, height, line_px);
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

/// The pane's image path for a test or a benchmark that has a frame and no terminal: one cache
/// per test thread, which is what a single pane holds.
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

/// The image the last [`picture`] composed, for a test that compares it with a whole compose:
/// read back from the streamed [`Pixels`], whose bytes are the ones the view uploads.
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

/// Atlas cache sizes in the test cache, for the ignored cold-clusters bench.
#[cfg(test)]
fn atlas_cache_sizes_for_test() -> (usize, usize, usize, usize) {
    TEST.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|cache| cache.raster.atlas_cache_sizes())
            .unwrap_or_default()
    })
}

/// Whether two frames carry the same placements: the same images, in the same places, at the
/// same sizes. An image's pixels are one `Arc` per engine readback, so two placements built from
/// one image generation share it, and a new video frame under the same image id does not.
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

/// The line a band holds: the overscan row above the viewport, the viewport's rows, then the one
/// below it.
fn band_line(frame: &Frame, band: usize) -> Option<&Line> {
    if band == 0 {
        frame.lead.as_ref()
    } else if band <= usize::from(frame.rows) {
        frame.lines.get(band - 1)
    } else if band == usize::from(frame.rows) + 1 {
        frame.trail.as_ref()
    } else {
        None
    }
}

/// How far the viewport stepped between two frames, in bands, with the bands that do not line up
/// with the image it already holds. Positive is the content moving down the image, which is the
/// viewport going back into history; negative is content moving up, which is a program's output
/// scrolling the screen. `None` when no step fits.
///
/// Every band it does not list holds exactly what the band it moves there holds: a line that
/// compares equal is painted equal, which is the rule the per-row diff already trusts.
fn stepped(cache: &Cache, frame: &Frame, total: usize) -> Option<(isize, Vec<usize>)> {
    // A step big enough to be a jump (a scrollbar, a page of history) is cheaper painted whole.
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
        // A scroll paints the bands that entered at an edge; anything past that is not a step.
        if paints.len() as isize <= step.abs() + 2 {
            return Some((step, paints));
        }
    }
    None
}

/// Moves the image by `step` bands in place: what a scroll keeps is the pixels it already has.
fn shift_pixels(rgba: &mut [u8], row_bytes: usize, total: usize, step: isize) {
    if step > 0 {
        let step = step as usize;
        rgba.copy_within(0..(total - step) * row_bytes, step * row_bytes);
    } else {
        let step = (-step) as usize;
        rgba.copy_within(step * row_bytes..total * row_bytes, 0);
    }
}
