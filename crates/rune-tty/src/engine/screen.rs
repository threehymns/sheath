//! What the program drew, read back out of libghostty: one run per pen change, cell backgrounds
//! and cell-filling shapes resolved against the terminal's palette, and the overscan rows above
//! and below the viewport. The view is the only consumer.

use std::time::Instant;

use ghostty_vt::render::{
    CellIteration, CellIterator, CursorVisualStyle, Dirty, RowIterator, Snapshot,
};
use ghostty_vt::screen::{CellSemanticContent, CellWide, RowSemanticPrompt};
use ghostty_vt::style::{RgbColor, StyleColor, Underline};
use rune::Color;

use super::Engine;
use crate::grid::{CursorShape, Frame, Line, Pen, Run, Shape, UnderlineKind};
use crate::shapes::{self, Metrics};

impl Engine {
    /// Whether the shell sits at an empty prompt: libghostty's OSC 133 mark (A seen, no
    /// command running through C/D) and nothing typed since it — neither written through
    /// [`write`](Engine::write) nor echoed into the cursor line's input cells. A shell that
    /// never marks its prompts is never at one, so a follow-up `cd` declines into it.
    pub fn at_prompt(&mut self) -> bool {
        self.sync_prompt();
        self.prompt_marked && !self.input_since_prompt && !self.line_has_input
    }

    /// Refreshes the prompt mark from libghostty and the cursor line from the screen. A mark
    /// newly seen starts a prompt cycle, so input typed at the last one no longer counts;
    /// a mark missed because a whole command cycle arrived in one chunk keeps its input
    /// marked, which declines a follow-up rather than typing into the wrong line.
    pub fn sync_prompt(&mut self) {
        let marked = self.vt.is_cursor_at_prompt().unwrap_or(false);
        if marked && !self.prompt_marked {
            self.input_since_prompt = false;
        }
        self.prompt_marked = marked;
        self.line_has_input = marked && self.cursor_line_has_input();
    }

    /// Whether the cursor's row holds typed input: a cell libghostty tags as input (OSC 133
    /// B) with text in it. Keystrokes reach the screen only as this echo, so the line's own
    /// contents are the record of them.
    fn cursor_line_has_input(&mut self) -> bool {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return false;
        };
        let Some(cursor) = snapshot.cursor_viewport().ok().flatten() else {
            return false;
        };
        let Ok(mut rows_iter) = RowIterator::new() else {
            return false;
        };
        let Ok(mut iter) = rows_iter.update(&snapshot) else {
            return false;
        };
        let Ok(mut cells_iter) = CellIterator::new() else {
            return false;
        };
        let mut row = None;
        for _ in 0..=cursor.y {
            row = iter.next();
            if row.is_none() {
                break;
            }
        }
        let Some(row) = row else {
            return false;
        };
        let Ok(mut cells) = cells_iter.update(row) else {
            return false;
        };
        while let Some(cell) = cells.next() {
            let Ok(raw) = cell.raw_cell() else {
                continue;
            };
            if raw.semantic_content() == Ok(CellSemanticContent::Input)
                && raw.codepoint().unwrap_or(0) != 0
            {
                return true;
            }
        }
        false
    }

    /// The first or the last row of the viewport. The last one is walked to, since a row's cells
    /// are only valid until the next `next()`.
    pub fn read_edge(&mut self, last: bool) -> Option<Line> {
        let snapshot = self.render.update(&self.vt).ok()?;
        let colors = snapshot.colors().ok()?;
        let default_fg = color(colors.foreground);
        let default_bg = color(colors.background);
        let mut rows_iter = RowIterator::new().ok()?;
        let mut iter = rows_iter.update(&snapshot).ok()?;
        let mut cells_iter = CellIterator::new().ok()?;
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut line = None;
        // Walking to the last row is cheap; scraping every row to keep only it was not.
        // `rows()` failing falls back to scraping each row. When it succeeds, `rows() - 1`
        // is taken as the row iterator's last index — the same rows-to-iterator
        // correspondence `fill_into` already trusts when it walks `0..rows`. If that count
        // is ahead of the iterator, or updating the kept row fails, this returns `None`
        // where scraping every row would have kept the last row it managed to read.
        // `Dirty::Full` below means no row this read skipped is trusted by the next fill.
        let kept = if last {
            snapshot
                .rows()
                .ok()
                .map(|rows| rows.saturating_sub(1) as usize)
        } else {
            Some(0)
        };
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

    /// Whether anything is typed on the prompt line the cursor sits on: an input cell (OSC
    /// 133) holding a character, on the prompt row or a continuation below it up to the
    /// cursor. `true` also when that cannot be read — unknown counts as typed, so a caller
    /// that acts on the answer errs toward leaving the line alone.
    pub fn prompt_has_input(&mut self) -> bool {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return true;
        };
        let found = prompt_input_in(&snapshot);
        // Reading the rows consumed the snapshot's dirty state, as in `read_edge`: the next
        // fill reads the screen in full rather than trusting rows this look skipped.
        let _ = snapshot.set_dirty(Dirty::Full);
        found.unwrap_or(true)
    }

    /// Reads the screen into `out`, and adds the time it took to the frame's accounting.
    pub fn fill(&mut self, out: &mut Frame) {
        let at = Instant::now();
        self.fill_into(out);
        // Every readback is a new image even when it painted the same thing: the view's cache
        // tells one frame from the next on this, so a build that only moved the hover underline
        // reuses the last image instead of compositing the grid again.
        out.generation = out.generation.wrapping_add(1);
        self.readback_time += at.elapsed();
    }

    /// Reads the screen into `out`, reusing its buffers. Only rows libghostty reports as dirty
    /// are read again, and a cell with no styling skips the colour calls that would find none;
    /// cells past a row's last visible glyph are not built at all.
    fn fill_into(&mut self, out: &mut Frame) {
        // Images first: they are the terminal's own state, not part of the row snapshot, and
        // reading them needs the terminal from both sides.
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
        // A program that set its own background with OSC 11 (a TUI matching its theme, say)
        // draws on that colour, not on the one the pane started with.
        out.background = Some(defaults.1);
        let cols = snapshot.cols().unwrap_or(self.cols);
        let rows = snapshot.rows().unwrap_or(self.rows);
        if out.cols != cols || out.rows != rows || out.lines.len() != rows as usize {
            self.force_full = true;
        }
        out.cols = cols;
        out.rows = rows;
        // Only a partial render state is worth walking: a clean one has marked nothing dirty
        // since the last readback, so every row is the row the frame already holds. Anything
        // that changes what the viewport shows (a scroll, a resize, the theme) says so through
        // `force_full` instead, so a clean state is the frame a smooth scroll draws for most of
        // its notches, and re-reading the whole screen for it was the largest thing the pane did
        // per frame.
        // OSC 10 and 11 move the default colours under rows that are already on screen, and
        // libghostty marks no row dirty for either: a row read before the move holds the colour
        // it was read in, so the whole grid is read again when the pair changes. A theme switch
        // arrives here too, since it sets the same two defaults.
        let mut edges_stale = false;
        if self.defaults.is_some_and(|drawn| drawn != defaults) {
            self.force_full = true;
            // The rows above and below the viewport were read against the old pair as well.
            // They are read again at the end of this fill, once the snapshot is done with, so
            // this frame draws them in the new colour instead of a blank strip.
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
        // An iterator that cannot be made, or a row whose cells cannot be walked, leaves this
        // frame without rows it never read, and the snapshot is marked clean either way: the
        // next fill reads all of it rather than trusting rows this one did not reach.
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
        for index in 0..rows as usize {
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
            let line = &mut out.lines[index];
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
        // DECSCUSR picks the shape and OSC 12 the colour: a program that asks for a bar cursor
        // in its insert mode, or tints the cursor to match its own theme, draws in Ghostty
        // exactly what it asked for, and the pane reads the same two pieces of state.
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
        // Search matches come from the search, not the render state: they move with the query
        // or the selected match while the grid itself does not change. Read last, so the
        // snapshot's borrow of the terminal is over.
        super::find::fill_matches(self, out);
    }
}

/// Whether the prompt the cursor sits in has typed input on it, in one snapshot look: the
/// last prompt row at or above the cursor bounds the current prompt (earlier prompts are
/// finished commands), and any input cell from there to the cursor row is a partial line.
fn prompt_input_in(snapshot: &Snapshot<'_>) -> Option<bool> {
    let cursor = snapshot.cursor_viewport().ok()??;
    let target = i32::from(cursor.y);
    let mut rows_iter = RowIterator::new().ok()?;
    let mut iter = rows_iter.update(snapshot).ok()?;
    let mut start = None;
    while let Some(row) = iter.next() {
        let y = row.viewport_y().ok()?;
        if y > target {
            break;
        }
        if row.raw_row().ok()?.semantic_prompt().ok()? == RowSemanticPrompt::Prompt {
            start = Some(y);
        }
    }
    let start = start?;
    let mut rows_iter = RowIterator::new().ok()?;
    let mut iter = rows_iter.update(snapshot).ok()?;
    let mut cells_iter = CellIterator::new().ok()?;
    while let Some(row) = iter.next() {
        let y = row.viewport_y().ok()?;
        if y < start {
            continue;
        }
        if y > target {
            break;
        }
        let mut cells = cells_iter.update(row).ok()?;
        while let Some(cell) = cells.next() {
            let raw = cell.raw_cell().ok()?;
            if raw
                .semantic_content()
                .unwrap_or(CellSemanticContent::Output)
                == CellSemanticContent::Input
                && raw.codepoint().unwrap_or(0) != 0
            {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// The one character a cell holds, when it holds exactly one.
fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Fills one line from a row's cells: one run per change of pen, and no cell work for the blank
/// tail of a row.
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
        // A wide character covers two cells, and the cell it covers holds no character of its
        // own: it belongs to the wide cell's run, not to a blank of its own, which is what keeps
        // the row's text from drawing a space the grid does not have. The cell a soft wrap
        // leaves at the end of a row is the same: its wide character is on the row above. Each
        // of the two is a column of the row, so the counter still steps once per cell.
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
        // A cell's background does not have to live in its style: an erase paints the pen's
        // background straight into the cells, which is how a program like an editor fills its
        // base colour, and those cells report no styling at all. Read for every cell, since
        // reading it only for the styled ones left them with the pane's own colour until a
        // character was written over them.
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
        // A cell-filling character is drawn from the cell's own rectangle, not from the font's
        // glyph: the glyph is only exactly one cell if the family was designed that way, and a
        // hairline between two of them reads as a broken bar or a rule that does not join. The
        // text keeps a space in that cell, so the byte-to-cell mapping the runs use still holds
        // and the font draws nothing underneath the shape.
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
        // A blank cell still belongs to the row when it carries a background or a style: a
        // full-width bar is spaces, and trimming them would cut the bar short. A shape is
        // visible for the same reason, so its column is kept too.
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
    // Trailing blanks only pad the row; dropping them keeps every line's text short.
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

/// SGR 4's underline styles, in the renderer's own terms. A style a later libghostty adds
/// draws as the single rule rather than nothing.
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

/// DECSCUSR's shape, in the renderer's own terms. Any shape a later libghostty adds draws as
/// the default block rather than nothing.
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
