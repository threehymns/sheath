//! One paint pass over the grid's image: the kitty placements under and over the text, and the
//! rows of the bands that changed, on this thread or split across the cores. The cache in the
//! parent module decides which bands a frame needs; this module only turns a pass into pixels.

use unicode_segmentation::UnicodeSegmentation;

use crate::grid::{Frame, ImageLayer, Line, Pen, Placement};

use super::atlas::{Atlas, ascii_run};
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

/// The bands these placements cover, each with the x-range it covers in device pixels,
/// mirroring `paint_image`'s clipping: the overscan row shifts them down one band, and a
/// placement wholly outside the image covers no band.
pub(super) fn placement_band_spans(
    placements: &[Placement],
    scale: f32,
    width: u32,
    height: u32,
    line_px: u32,
) -> Vec<(usize, u32, u32)> {
    let line_px = line_px as i32;
    let mut spans = Vec::new();
    for placement in placements {
        if placement.data.width == 0 || placement.data.height == 0 {
            continue;
        }
        let x0 = (placement.x * scale).round() as i32;
        let w = (placement.w * scale).round().max(1.0) as i32;
        let left = x0.max(0);
        let right = (x0 + w).min(width as i32);
        if left >= right {
            continue;
        }
        let y0 = (placement.y * scale).round() as i32 + line_px;
        let h = (placement.h * scale).round().max(1.0) as i32;
        let start = y0.max(0);
        let end = (y0 + h).min(height as i32);
        if start < end {
            let first = (start / line_px) as usize;
            let last = ((end - 1) / line_px) as usize;
            for band in first..=last {
                spans.push((band, left as u32, right as u32));
            }
        }
    }
    spans
}

/// What one column is painted with: the cluster drawn there (a wide one also marks the cell
/// after it), the pen that drew it, and the covering run's pen (its background and rules).
#[derive(Clone, Copy, Default, PartialEq)]
struct ColCell<'a> {
    cluster: Option<&'a str>,
    glyph_pen: Option<Pen>,
    range_pen: Option<Pen>,
    wide_second: bool,
}

/// Fills `cells` with what `paint_line` draws per column. `false` when two runs or clusters
/// land on one column or a shape spills past its cell: the caller widens to the whole line.
fn line_cells<'a>(line: &'a Line, cells: &mut [ColCell<'a>]) -> bool {
    // A shape paints inside its own cell; one that reaches past it can touch a column this
    // signature never attributes to it.
    if line
        .shapes
        .iter()
        .any(|shape| shape.rect[0] < 0.0 || shape.rect[2] > 1.0)
    {
        return false;
    }
    for run in &line.runs {
        for col in run.cols.0..run.cols.1 {
            let Some(cell) = cells.get_mut(col as usize) else {
                break;
            };
            if cell.range_pen.is_some() {
                return false;
            }
            cell.range_pen = Some(run.pen);
        }
        let text = line.text.get(run.start..run.end).unwrap_or_default();
        // The same walk `paint_line` makes: a wide column advances two cells, and the cluster
        // past the run's own range is still drawn in the run's pen.
        let first_wide = line
            .wide
            .partition_point(|column| u32::from(*column) < u32::from(run.cols.0));
        let wide_here = line
            .wide
            .get(first_wide)
            .is_some_and(|column| u32::from(*column) < u32::from(run.cols.1));
        if ascii_run(text) && !wide_here {
            for (at, _) in text.bytes().enumerate() {
                let Some(cell) = cells.get_mut(run.cols.0 as usize + at) else {
                    break;
                };
                if cell.cluster.is_some() {
                    return false;
                }
                cell.cluster = Some(&text[at..at + 1]);
                cell.glyph_pen = Some(run.pen);
            }
        } else {
            let mut col = run.cols.0 as usize;
            for cluster in text.graphemes(true) {
                let Some(cell) = cells.get_mut(col) else {
                    break;
                };
                if cell.cluster.is_some() {
                    return false;
                }
                let wide = line
                    .wide
                    .binary_search_by_key(&(col as u32), |column| u32::from(*column))
                    .is_ok();
                cell.cluster = Some(cluster);
                cell.glyph_pen = Some(run.pen);
                if wide && let Some(second) = cells.get_mut(col + 1) {
                    if second.cluster.is_some() {
                        return false;
                    }
                    second.cluster = Some(cluster);
                    second.glyph_pen = Some(run.pen);
                    second.wide_second = true;
                }
                col += if wide { 2 } else { 1 };
            }
        }
    }
    true
}

/// The columns whose rendered output can differ between two versions of a line, inclusive,
/// widened one cell each side for glyph spill. The whole line when nothing tells narrow.
pub(super) fn changed_columns(old: Option<&Line>, new: Option<&Line>, cols: u16) -> (u16, u16) {
    let cols = cols as usize;
    if cols == 0 {
        return (0, 0);
    }
    let blank = Line::default();
    let old = old.unwrap_or(&blank);
    let new = new.unwrap_or(&blank);
    let mut grown: Option<(usize, usize)> = None;
    let mut grow = |lo: usize, hi: usize| {
        let lo = lo.min(cols - 1);
        let hi = hi.min(cols - 1);
        grown = Some(match grown {
            Some((first, last)) => (first.min(lo), last.max(hi)),
            None => (lo, hi),
        });
    };
    let mut before = vec![ColCell::default(); cols];
    let mut after = vec![ColCell::default(); cols];
    if !line_cells(old, &mut before) || !line_cells(new, &mut after) {
        return (0, (cols - 1) as u16);
    }
    for col in 0..cols {
        if before[col] != after[col] {
            grow(col, col);
        }
    }
    // The washes and shapes paint per column over the runs, so each one's columns join the
    // span whenever they differ: a selection that only moved mid-line stays mid-line.
    if old.selection != new.selection {
        for selection in [old.selection, new.selection].into_iter().flatten() {
            grow(selection.0 as usize, selection.1 as usize);
        }
    }
    if old.matches != new.matches {
        for mark in old.matches.iter().chain(new.matches.iter()) {
            grow(mark.cols.0 as usize, mark.cols.1 as usize);
        }
    }
    if old.shapes != new.shapes {
        for shape in old.shapes.iter().chain(new.shapes.iter()) {
            grow(shape.col as usize, shape.col as usize);
        }
    }
    match grown {
        Some((lo, hi)) => (lo.saturating_sub(1) as u16, ((hi + 1).min(cols - 1)) as u16),
        None => (0, (cols - 1) as u16),
    }
}

/// Widens band `band`'s recorded span to cover `span` too, in device pixels.
pub(super) fn union_span(spans: &mut [Option<(u32, u32)>], band: usize, span: (u32, u32)) {
    if let Some(slot) = spans.get_mut(band) {
        *slot = Some(match *slot {
            Some((lo, hi)) => (lo.min(span.0), hi.max(span.1)),
            None => span,
        });
    }
}

/// The device-pixel span of the inclusive columns `changed_columns` returned.
pub(super) fn columns_px(cols: (u16, u16), cell_px: u32, width: u32) -> (u32, u32) {
    (
        u32::from(cols.0) * cell_px,
        ((u32::from(cols.1) + 1) * cell_px).min(width),
    )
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

/// How many rects one partial paint hands the runtime at most. Its dirty history resets to
/// a whole upload past sixty-four rects held between frames, so merging to half that keeps
/// an alternating screen (every other row changed) a partial upload instead of a cliff.
const MAX_DIRTY_RECTS: usize = 32;

/// The rects a partial paint copies into the streamed image: one per band in the sorted,
/// deduped `bands`, narrowed to its span in `spans`, same-span neighbours merged, then the
/// smallest gaps merged until at most [`MAX_DIRTY_RECTS`] remain; the whole image if shifted.
pub(super) fn band_rects(
    bands: &[usize],
    spans: &[(u32, u32)],
    shifted: bool,
    width: u32,
    height: u32,
    line_px: u32,
) -> Vec<[u32; 4]> {
    if shifted || bands.is_empty() {
        return vec![[0, 0, width, height]];
    }
    let mut rects: Vec<[u32; 4]> = Vec::with_capacity(bands.len());
    for (index, &band) in bands.iter().enumerate() {
        let (x0, x1) = spans.get(index).copied().unwrap_or((0, width));
        let y = band as u32 * line_px;
        if let Some(last) = rects.last_mut()
            && last[0] == x0
            && last[2] == x1 - x0
            && last[1] + last[3] == y
        {
            last[3] += line_px;
            continue;
        }
        rects.push([x0, y, x1 - x0, line_px]);
    }
    while rects.len() > MAX_DIRTY_RECTS {
        // The neighbours whose union adds the least upload: the narrowest gap first, then
        // the smallest merged area.
        let mut best = 0;
        let mut best_key = (u64::MAX, u64::MAX);
        for index in 0..rects.len() - 1 {
            let [ax, ay, aw, ah] = rects[index];
            let [bx, by, bw, bh] = rects[index + 1];
            let gap = u64::from(by.saturating_sub(ay + ah));
            let merged_w = (ax + aw).max(bx + bw) - ax.min(bx);
            let merged_h = (by + bh) - ay;
            let key = (gap, u64::from(merged_w) * u64::from(merged_h));
            if key < best_key {
                best_key = key;
                best = index;
            }
        }
        let next = rects.remove(best + 1);
        let rect = &mut rects[best];
        let x1 = (rect[0] + rect[2]).max(next[0] + next[2]);
        rect[0] = rect[0].min(next[0]);
        rect[2] = x1 - rect[0];
        rect[3] = (next[1] + next[3]) - rect[1];
    }
    rects
}
