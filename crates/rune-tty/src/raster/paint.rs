use unicode_segmentation::UnicodeSegmentation;

use super::atlas::{Atlas, Glyph, ascii_run};
use super::{Palette, rgb};
use crate::grid::{Line, Pen, UnderlineKind};

const GLYPH_SIZE: f32 = 0.78;
const BASELINE: f32 = 0.8;

const ITALIC_SHEAR: f32 = 0.22;

pub fn glyph_size(line_px: u32) -> u32 {
    (line_px as f32 * GLYPH_SIZE).round().max(4.0) as u32
}

pub struct Surface<'a> {
    dst: &'a mut [u8],
    width: u32,
    height: u32,
    bg: [u8; 3],
}

struct Rect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl<'a> Surface<'a> {
    pub fn new(dst: &'a mut [u8], width: u32, height: u32, bg: [u8; 3]) -> Surface<'a> {
        Surface {
            dst,
            width,
            height,
            bg,
        }
    }

    fn fill(&mut self, rect: Rect, color: [u8; 3]) {
        let x0 = rect.x0.clamp(0, self.width as i32);
        let x1 = rect.x1.clamp(0, self.width as i32);
        let y0 = rect.y0.max(0);
        let y1 = rect.y1.max(0);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let pixel = [color[0], color[1], color[2], 255];
        let span = (x1 - x0) as usize * 4;
        for y in y0..y1 {
            let at = ((y as u32 * self.width + x0 as u32) * 4) as usize;
            if at + span <= self.dst.len() {
                fill_span(&mut self.dst[at..at + span], pixel);
            }
        }
    }

    fn blend(&mut self, rect: Rect, color: [u8; 3], alpha: u8) {
        let x0 = rect.x0.clamp(0, self.width as i32);
        let x1 = rect.x1.clamp(0, self.width as i32);
        let y0 = rect.y0.clamp(0, self.height as i32);
        let y1 = rect.y1.clamp(0, self.height as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for y in y0..y1 {
            let start = ((y as u32 * self.width + x0 as u32) * 4) as usize;
            let end = ((y as u32 * self.width + x1 as u32) * 4) as usize;
            for pixel in self.dst[start..end].as_chunks_mut::<4>().0 {
                over(pixel, color, alpha, self.bg);
            }
        }
    }

    fn blit(&mut self, x: i32, y: i32, glyph: &Glyph, color: [u8; 3], shear: f32) {
        if glyph.color {
            self.blit_color(x, y, glyph);
            return;
        }
        for row in 0..glyph.height {
            let py = y + row as i32;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let dx = if shear == 0.0 {
                0
            } else {
                ((glyph.height - row) as f32 * shear).round() as i32
            };
            let left = x + dx;
            let skip = (-left).clamp(0, glyph.width as i32) as u32;
            let visible = (glyph.width - skip).min((self.width as i32 - left.max(0)).max(0) as u32);
            if visible == 0 {
                continue;
            }
            let mask_start = (row * glyph.width + skip) as usize;
            let mask = &glyph.pixels[mask_start..mask_start + visible as usize];
            let at = ((py as u32 * self.width + (left + skip as i32) as u32) * 4) as usize;
            let line = &mut self.dst[at..at + visible as usize * 4];
            for (pixel, &alpha) in line.as_chunks_mut::<4>().0.iter_mut().zip(mask) {
                over(pixel, color, alpha, self.bg);
            }
        }
    }

    fn blit_color(&mut self, x: i32, y: i32, glyph: &Glyph) {
        for row in 0..glyph.height {
            let py = y + row as i32;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let skip = (-x).clamp(0, glyph.width as i32) as u32;
            let visible = (glyph.width - skip).min((self.width as i32 - x.max(0)).max(0) as u32);
            if visible == 0 {
                continue;
            }
            let start = ((row * glyph.width + skip) * 4) as usize;
            let src = &glyph.pixels[start..start + visible as usize * 4];
            let at = ((py as u32 * self.width + (x + skip as i32) as u32) * 4) as usize;
            let line = &mut self.dst[at..at + visible as usize * 4];
            for (pixel, rgba) in line
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<4>().0)
            {
                over_rgba(pixel, rgba, self.bg);
            }
        }
    }
}

pub fn paint_line(
    atlas: &Atlas,
    surface: &mut Surface,
    line: &Line,
    cell_px: u32,
    line_px: u32,
    palette: Palette,
) {
    let bottom = line_px as i32;
    for mark in &line.matches {
        surface.blend(
            Rect {
                x0: i32::from(mark.cols.0) * cell_px as i32,
                y0: 0,
                x1: (i32::from(mark.cols.1) + 1) * cell_px as i32,
                y1: bottom,
            },
            palette.search,
            if mark.current { 132 } else { 56 },
        );
    }
    if let Some((start, end)) = line.selection {
        surface.blend(
            Rect {
                x0: i32::from(start) * cell_px as i32,
                y0: 0,
                x1: (i32::from(end) + 1) * cell_px as i32,
                y1: bottom,
            },
            palette.selection,
            61,
        );
    }
    for run in &line.runs {
        let Some(bg) = run.pen.bg else { continue };
        surface.fill(
            Rect {
                x0: i32::from(run.cols.0) * cell_px as i32,
                y0: 0,
                x1: i32::from(run.cols.1) * cell_px as i32,
                y1: bottom,
            },
            rgb(bg),
        );
    }
    for shape in &line.shapes {
        let [x0, y0, x1, y1] = shape.rect;
        let left = ((f32::from(shape.col) + x0) * cell_px as f32).round() as i32;
        let right = ((f32::from(shape.col) + x1) * cell_px as f32).round() as i32;
        let shape_top = (y0 * line_px as f32).round() as i32;
        let shape_bottom = (y1 * line_px as f32).round() as i32;
        surface.fill(
            Rect {
                x0: left,
                y0: shape_top,
                x1: right,
                y1: shape_bottom,
            },
            rgb(shape.fg),
        );
    }
    let size = glyph_size(line_px);
    let baseline = (line_px as f32 * BASELINE) as i32;
    for run in &line.runs {
        let color = pen_color(run.pen, palette);
        let text = line.text.get(run.start..run.end).unwrap_or_default();
        let mut col = u32::from(run.cols.0);
        let first_wide = line
            .wide
            .partition_point(|column| u32::from(*column) < u32::from(run.cols.0));
        let wide_here = line
            .wide
            .get(first_wide)
            .is_some_and(|column| u32::from(*column) < u32::from(run.cols.1));
        if ascii_run(text) && !wide_here {
            let shear = if run.pen.italic { ITALIC_SHEAR } else { 0.0 };
            for byte in text.bytes() {
                let glyph = if byte == b' ' {
                    None
                } else {
                    atlas
                        .ascii_glyph(byte, size, run.pen.bold)
                        .and_then(|slot| atlas.glyph(slot))
                };
                if let Some(glyph) = glyph {
                    surface.blit(
                        col as i32 * cell_px as i32 + glyph.left,
                        baseline - glyph.top,
                        glyph,
                        color,
                        shear,
                    );
                }
                col = col.saturating_add(1);
            }
        } else {
            for cluster in text.graphemes(true) {
                let wide = line
                    .wide
                    .binary_search_by_key(&col, |column| u32::from(*column))
                    .is_ok();
                let advance = if wide { 2 } else { 1 };
                let mut chars = cluster.chars();
                let first = chars.next();
                if first
                    .is_none_or(|first| first.is_control() || first == ' ' || format_char(first))
                {
                    col = col.saturating_add(advance);
                    continue;
                }
                for placed in atlas.cluster(cluster, size, run.pen.bold) {
                    let Some(glyph) = atlas.glyph(placed.slot) else {
                        continue;
                    };
                    let at = col;
                    let left = if wide && glyph.color {
                        at as i32 * cell_px as i32 + (2 * cell_px as i32 - glyph.width as i32) / 2
                    } else {
                        at as i32 * cell_px as i32 + glyph.left
                    };
                    surface.blit(
                        left + placed.x,
                        baseline - glyph.top,
                        glyph,
                        color,
                        if run.pen.italic && !glyph.color {
                            ITALIC_SHEAR
                        } else {
                            0.0
                        },
                    );
                }
                col = col.saturating_add(advance);
            }
        }
        let x0 = i32::from(run.cols.0) * cell_px as i32;
        let x1 = i32::from(run.cols.1) * cell_px as i32;
        if run.pen.underline != UnderlineKind::None {
            let thickness = (line_px / 14).max(1) as i32;
            let top = baseline + thickness;
            let ink = run.pen.underline_color.map(rgb).unwrap_or(color);
            let mut rule = |y: i32, left: i32, right: i32| {
                surface.fill(
                    Rect {
                        x0: left,
                        y0: y,
                        x1: right,
                        y1: y + thickness,
                    },
                    ink,
                );
            };
            match run.pen.underline {
                UnderlineKind::None => {}
                UnderlineKind::Single => rule(top, x0, x1),
                UnderlineKind::Double => {
                    rule(top, x0, x1);
                    rule(top + thickness + 1, x0, x1);
                }
                UnderlineKind::Dotted => {
                    let period = (cell_px as i32 / 2).max(2);
                    let ink = thickness.max(1);
                    let mut x = x0;
                    while x < x1 {
                        rule(top, x, (x + ink).min(x1));
                        x += period;
                    }
                }
                UnderlineKind::Dashed => {
                    let period = cell_px as i32;
                    let dash = (period / 2).max(2);
                    let mut x = x0;
                    while x < x1 {
                        rule(top, x, (x + dash).min(x1));
                        x += period;
                    }
                }
                UnderlineKind::Curly => {
                    let step = thickness.max(1);
                    let rise = (thickness * 2).max(2);
                    let mut x = x0;
                    let mut up = true;
                    while x < x1 {
                        let y = if up { top } else { top + rise };
                        rule(y, x, (x + step).min(x1));
                        x += step;
                        up = !up;
                    }
                }
            }
        }
        if run.pen.strike {
            let thickness = (line_px / 14).max(1) as i32;
            let middle = line_px as i32 / 2;
            surface.fill(
                Rect {
                    x0,
                    y0: middle,
                    x1,
                    y1: middle + thickness,
                },
                color,
            );
        }
    }
}

fn pen_color(pen: Pen, palette: Palette) -> [u8; 3] {
    let color = rgb(pen.fg);
    if pen.faint {
        [
            ((u16::from(color[0]) + u16::from(palette.bg[0])) / 2) as u8,
            ((u16::from(color[1]) + u16::from(palette.bg[1])) / 2) as u8,
            ((u16::from(color[2]) + u16::from(palette.bg[2])) / 2) as u8,
        ]
    } else {
        color
    }
}

fn format_char(c: char) -> bool {
    matches!(
        c as u32,
        0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

fn over(pixel: &mut [u8; 4], color: [u8; 3], alpha: u8, bg: [u8; 3]) {
    let src = u32::from(alpha);
    if src == 0 {
        return;
    }
    let inv = 255 - src;
    if pixel[3] == 0 {
        for channel in 0..3 {
            pixel[channel] =
                ((u32::from(color[channel]) * src + u32::from(bg[channel]) * inv) / 255) as u8;
        }
    } else {
        for channel in 0..3 {
            let under = u32::from(pixel[channel]);
            pixel[channel] = ((u32::from(color[channel]) * src + under * inv) / 255) as u8;
        }
    }
    pixel[3] = 255;
}

fn over_rgba(pixel: &mut [u8; 4], src: &[u8; 4], bg: [u8; 3]) {
    let alpha = u32::from(src[3]);
    if alpha == 0 {
        return;
    }
    let inv = 255 - alpha;
    let under = if pixel[3] == 0 {
        bg
    } else {
        [pixel[0], pixel[1], pixel[2]]
    };
    for channel in 0..3 {
        pixel[channel] =
            ((u32::from(src[channel]) * alpha + u32::from(under[channel]) * inv) / 255) as u8;
    }
    pixel[3] = 255;
}

fn fill_span(dst: &mut [u8], pixel: [u8; 4]) {
    let len = dst.len();
    if len < 4 {
        return;
    }
    dst[..4].copy_from_slice(&pixel);
    let mut filled = 4;
    while filled < len {
        let take = filled.min(len - filled);
        dst.copy_within(0..take, filled);
        filled += take;
    }
}
