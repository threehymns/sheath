use std::time::Instant;

use ghostty_vt::render::{CellIteration, CellIterator, CursorVisualStyle, Dirty, RowIterator};
use ghostty_vt::screen::CellWide;
use ghostty_vt::style::{RgbColor, StyleColor, Underline};
use rune::Color;

use super::Engine;
use crate::grid::{CursorShape, Frame, Line, Pen, Run, Shape, UnderlineKind};
use crate::shapes::{self, Metrics};

impl Engine {
    /// The first or the last row of the viewport. The last one is walked to, since a row's cells
    /// are only valid until the next `next()`.
    pub fn read_edge(&mut self, last: bool) -> Option<Line> {
        let snapshot = self.render.update(&self.vt).ok()?;
        let colors = snapshot.colors().ok()?;
        let default_fg = color(colors.foreground);
        let default_bg = color(colors.background);
        let kept = if last {
            let mut count_iter = RowIterator::new().ok()?;
            let mut count = count_iter.update(&snapshot).ok()?;
            let mut row_count = 0usize;
            while count.next().is_some() {
                row_count += 1;
            }
            row_count.checked_sub(1)
        } else {
            Some(0)
        };
        let mut rows_iter = RowIterator::new().ok()?;
        let mut iter = rows_iter.update(&snapshot).ok()?;
        let mut cells_iter = CellIterator::new().ok()?;
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut line = None;
        let mut index = 0usize;
        while let Some(row) = iter.next() {
            let row_index = index;
            index += 1;
            if kept.is_some_and(|kept| kept != row_index) {
                continue;
            }
            let selection = row
                .selection()
                .ok()
                .flatten()
                .map(|range| (range.start_x, range.end_x));
            let Ok(mut cells) = cells_iter.update(row) else {
                break;
            };
            let mut candidate = Line {
                selection,
                ..Line::default()
            };
            read_cells(
                &mut cells,
                &mut candidate,
                &mut scratch,
                default_fg,
                default_bg,
                self.metrics,
            );
            line = Some(candidate);
            if !last {
                break;
            }
        }
        self.scratch = scratch;
        let _ = snapshot.set_dirty(Dirty::Full);
        line
    }

    /// Reads the screen into `out`, and adds the time it took to the frame's accounting.
    pub fn fill(&mut self, out: &mut Frame) {
        let at = Instant::now();
        self.fill_into(out);
        out.generation = out.generation.wrapping_add(1);
        self.readback_time += at.elapsed();
    }

    fn fill_into(&mut self, out: &mut Frame) {
        self.read_images(out);
        if out.title != self.title {
            out.title.clone_from(&self.title);
        }
        let Ok(snapshot) = self.render.update(&self.vt) else {
            out.lines.clear();
            out.lead = None;
            return;
        };
        let Ok(colors) = snapshot.colors() else {
            out.lines.clear();
            out.lead = None;
            return;
        };
        let defaults = (color(colors.foreground), color(colors.background));
        out.background = Some(defaults.1);
        let cols = snapshot.cols().unwrap_or(self.cols);
        let rows = snapshot.rows().unwrap_or(self.rows);
        if out.cols != cols || out.rows != rows || out.lines.len() != rows as usize {
            self.force_full = true;
        }
        out.cols = cols;
        out.rows = rows;
        // OSC 10 and 11 move the default colours under rows that are already on screen, and
        // libghostty marks no row dirty for either: a row read before the move holds the colour
        // it was read in, so the whole grid is read again when the pair changes. A theme switch
        // arrives here too, since it sets the same two defaults.
        let mut edges_stale = false;
        if self.defaults.is_some_and(|drawn| drawn != defaults) {
            self.force_full = true;
            edges_stale = self.lead.is_some() || self.trail.is_some();
            self.edges_at = None;
            self.lead = None;
            self.trail = None;
        }
        self.defaults = Some(defaults);
        let full = self.force_full
            || !matches!(snapshot.dirty().ok(), Some(Dirty::Partial | Dirty::Clean));
        self.force_full = false;
        let (default_fg, default_bg) = defaults;
        while out.lines.len() < rows as usize {
            out.lines.push(Line::default());
        }
        out.lines.truncate(rows as usize);
        let Ok(mut rows_iter) = RowIterator::new() else {
            self.force_full = true;
            return;
        };
        let Ok(mut iter) = rows_iter.update(&snapshot) else {
            self.force_full = true;
            return;
        };
        let Ok(mut cells_iter) = CellIterator::new() else {
            self.force_full = true;
            return;
        };
        let mut scratch = std::mem::take(&mut self.scratch);
        for line in out.lines.iter_mut().take(rows as usize) {
            let Some(row) = iter.next() else {
                break;
            };
            if !full && !row.dirty().unwrap_or(true) {
                continue;
            }
            let selection = row
                .selection()
                .ok()
                .flatten()
                .map(|range| (range.start_x, range.end_x));
            let Ok(mut cells) = cells_iter.update(row) else {
                self.force_full = true;
                break;
            };
            line.text.clear();
            line.runs.clear();
            line.wide.clear();
            line.shapes.clear();
            line.selection = selection;
            read_cells(
                &mut cells,
                line,
                &mut scratch,
                default_fg,
                default_bg,
                self.metrics,
            );
            let _ = row.set_dirty(false);
        }
        self.scratch = scratch;
        let _ = snapshot.set_dirty(Dirty::Clean);
        out.cursor = snapshot
            .cursor_viewport()
            .ok()
            .flatten()
            .filter(|_| snapshot.cursor_visible().unwrap_or(true))
            .map(|at| (at.x, at.y));
        out.cursor_shape = cursor_shape(
            snapshot
                .cursor_visual_style()
                .unwrap_or(CursorVisualStyle::Block),
        );
        // Only a colour the program set: libghostty reports the effective colour, which is the
        // theme's own until an OSC 12 (or 112, back again) moves it, and the pane draws its
        // unfocused cursor in a different colour from the theme's.
        let default_cursor = self.vt.default_cursor_color().ok().flatten();
        out.cursor_blink = snapshot.cursor_blinking().unwrap_or(false);
        out.cursor_color = snapshot
            .cursor_color()
            .ok()
            .flatten()
            .filter(|set| Some(*set) != default_cursor)
            .map(color);
        if edges_stale {
            self.edges_at = Some(self.applied);
            self.fetch_edges();
        }
        if self.edges_at == Some(self.applied) {
            out.lead.clone_from(&self.lead);
            out.trail.clone_from(&self.trail);
        } else {
            out.lead = None;
            out.trail = None;
        }
        super::find::fill_matches(self, out);
    }
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

fn read_cells(
    cells: &mut CellIteration<'_>,
    line: &mut Line,
    scratch: &mut String,
    default_fg: Color,
    default_bg: Color,
    metrics: Metrics,
) {
    let mut used = 0usize;
    let mut used_cols = 0u16;
    let mut col = 0u16;
    while let Some(cell) = cells.next() {
        let wide = cell
            .raw_cell()
            .and_then(|cell| cell.wide())
            .unwrap_or(CellWide::Narrow);
        if matches!(wide, CellWide::SpacerTail | CellWide::SpacerHead) {
            col = col.saturating_add(1);
            continue;
        }
        let width = if matches!(wide, CellWide::Wide) { 2 } else { 1 };
        let styled = cell.has_styling().unwrap_or(true);
        let bg = cell.bg_color().ok().flatten().map(color);
        let pen = if styled {
            let style = cell.style().unwrap_or_default();
            let fg = cell.fg_color().ok().flatten().map(color);
            let (fg, bg) = if style.inverse {
                (bg.unwrap_or(default_bg), Some(fg.unwrap_or(default_fg)))
            } else {
                (fg.unwrap_or(default_fg), bg)
            };
            Pen {
                fg,
                bg: bg.filter(|paint| *paint != default_bg),
                bold: style.bold,
                italic: style.italic,
                faint: style.faint,
                underline: underline_kind(style.underline),
                underline_color: match style.underline_color {
                    StyleColor::Rgb(rgb) => Some(color(rgb)),
                    _ => None,
                },
                strike: style.strikethrough,
            }
        } else {
            Pen {
                fg: default_fg,
                bg: bg.filter(|paint| *paint != default_bg),
                ..Pen::default()
            }
        };
        scratch.clear();
        if cell.graphemes_utf8(scratch).is_err() || scratch.is_empty() {
            scratch.push(' ');
        }
        let mut filled = false;
        if let Some(c) = single(scratch)
            && let Some(shape) = shapes::cell(c, metrics)
        {
            for index in 0..shape.len() {
                line.shapes.push(Shape {
                    col,
                    rect: shape.get(index),
                    fg: pen.fg,
                });
            }
            scratch.clear();
            scratch.push(' ');
            filled = true;
        }
        let start = line.text.len();
        line.text.push_str(scratch);
        let end = line.text.len();
        if width == 2 {
            line.wide.push(col);
        }
        if scratch != " " || styled || pen.bg.is_some() || filled {
            used = end;
            used_cols = col + width;
        }
        let cols = (col, col + width);
        col = col.saturating_add(1);
        match line.runs.last_mut() {
            Some(run) if run.pen == pen => {
                run.end = end;
                run.cols.1 = cols.1;
            }
            _ => line.runs.push(Run {
                start,
                end,
                cols,
                pen,
            }),
        }
    }
    if line.text.len() > used {
        line.text.truncate(used);
        line.runs.retain(|run| run.start < used);
        for run in &mut line.runs {
            run.cols.1 = run.cols.1.min(used_cols);
        }
        if let Some(last) = line.runs.last_mut() {
            last.end = last.end.min(used);
        }
    }
}

fn underline_kind(style: Underline) -> UnderlineKind {
    match style {
        Underline::None => UnderlineKind::None,
        Underline::Double => UnderlineKind::Double,
        Underline::Curly => UnderlineKind::Curly,
        Underline::Dotted => UnderlineKind::Dotted,
        Underline::Dashed => UnderlineKind::Dashed,
        _ => UnderlineKind::Single,
    }
}

fn cursor_shape(style: CursorVisualStyle) -> CursorShape {
    match style {
        CursorVisualStyle::Bar => CursorShape::Bar,
        CursorVisualStyle::Underline => CursorShape::Underline,
        CursorVisualStyle::BlockHollow => CursorShape::Hollow,
        _ => CursorShape::Block,
    }
}

fn color(rgb: RgbColor) -> Color {
    let decode = rune::color::srgb_decode;
    Color {
        r: decode(f32::from(rgb.r) / 255.0),
        g: decode(f32::from(rgb.g) / 255.0),
        b: decode(f32::from(rgb.b) / 255.0),
        a: 1.0,
    }
}
