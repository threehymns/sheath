//! One row of the text renderer: its selection, backgrounds, cell-filling shapes and styled
//! spans, built as elements. The desktop default streams the whole grid as one texture instead
//! and never calls this; the text renderer and the web build draw rows this way.

#![cfg(any(feature = "text-renderer", not(has_engine)))]

use crate::grid::{Line, Pen, UnderlineKind};
use rune::{El, Span, Transition, el, text};
use rune_kit::Kit;

/// The geometry and colours a row is built with: the terminal's background, the mono style,
/// and the cell and row size.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RowStyle {
    pub(crate) background: rune::Color,
    pub(crate) mono: rune::TextStyle,
    pub(crate) cell: f32,
    pub(crate) height: f32,
    pub(crate) scale: f32,
}

pub(crate) fn line_row(name: String, line: &Line, style: RowStyle, k: &'static Kit) -> El {
    let RowStyle {
        background,
        mono,
        cell,
        height,
        scale,
    } = style;
    // Rows are cut, never faded: a row slipping past an edge is clipped by the clip box, and a
    // mount or exit fade would make it pop in and out instead.
    let mut element = el()
        .key(name)
        .w_full()
        .h(height)
        .transition(Transition::none());
    // Search matches go in first, so the selection and the cell backgrounds draw over them, the
    // order the texture uses too.
    for mark in &line.matches {
        let width = span_cells(mark.cols) * cell;
        element = element.child(
            el().key(format!("match{}", mark.cols.0))
                .absolute(f32::from(mark.cols.0) * cell, 0.0)
                .w(width)
                .h(height)
                .transition(Transition::none())
                .fill(k.alpha(k.c.text_accent, if mark.current { 0.42 } else { 0.18 })),
        );
    }
    if let Some((start, end)) = line.selection {
        let width = span_cells((start, end)) * cell;
        element = element.child(
            el().key("selected")
                .absolute(f32::from(start) * cell, 0.0)
                .w(width)
                .h(height)
                .transition(Transition::none())
                .fill(k.alpha(k.c.text_accent, 0.24)),
        );
    }
    // Cell backgrounds are rectangles over the run's cells: flush with each other, the row edges
    // and the pane, which is what a terminal draws. The shaper's own span background pads and
    // rounds, so it is left off.
    // Overlay keys come from the cell they cover, never their position in the vector: a cell
    // that gains or loses a background or a shape changes the element at that cell alone. A
    // positional key would renumber every element to its right, remapping their rectangles
    // for a frame, which reads as a flash travelling along the rest of the row.
    for run in &line.runs {
        let Some(bg) = run.pen.bg else { continue };
        let width = f32::from(run.cols.1.saturating_sub(run.cols.0)) * cell;
        element = element.child(
            el().key(format!("bg{}", run.cols.0))
                .absolute(f32::from(run.cols.0) * cell, 0.0)
                .w(width)
                .h(height)
                .transition(Transition::none())
                .fill(bg),
        );
    }
    // Cell-filling characters are rectangles, not glyphs: their edges are snapped to whole
    // device pixels from the cell's own column, so two cells' rules abut instead of leaving the
    // hairline a font's glyph leaves when the family's design does not tile.
    let snap_x =
        |col: u16, fraction: f32| ((f32::from(col) + fraction) * cell * scale).round() / scale;
    // One cell can need several rectangles (a double cross, an arc), so the key is the cell's
    // column and the rectangle's ordinal within that cell. Both are stable when cells to the
    // left change shape; only the rects of the cell that changed are replaced.
    let mut ordinal = 0u16;
    let mut column = None;
    for shape in &line.shapes {
        if column != Some(shape.col) {
            column = Some(shape.col);
            ordinal = 0;
        }
        let key = format!("sh{}_{ordinal}", shape.col);
        ordinal = ordinal.saturating_add(1);
        let [x0, y0, x1, y1] = shape.rect;
        let (left, right) = (snap_x(shape.col, x0), snap_x(shape.col, x1));
        let top = (y0 * height * scale).round() / scale;
        let bottom = (y1 * height * scale).round() / scale;
        element = element.child(
            el().key(key)
                .absolute(left, top)
                .w(right - left)
                .h(bottom - top)
                .transition(Transition::none())
                .fill(shape.fg),
        );
    }
    let mut spans = Vec::with_capacity(line.runs.len());
    let mut default = k.c.text_base;
    for run in &line.runs {
        let fg = pen_color(run.pen, background);
        default = fg;
        spans.push(Span {
            start: run.start as u32,
            end: run.end as u32,
            weight: run.pen.bold.then_some(700.0),
            mono: true,
            size: None,
            color: Some(fg),
            bg: None,
            bg_pad: 0.0,
            // A span can carry one rule, not the style SGR 4 asked for: the raster renderer
            // draws the squiggle and the doubled rule, and this one underlines the text.
            underline: (run.pen.underline != UnderlineKind::None)
                .then(|| run.pen.underline_color.unwrap_or(fg)),
            italic: run.pen.italic,
        });
    }
    let mut body = text(line.text.clone())
        .key("text")
        .font(mono)
        .color(default)
        .spans(spans)
        .shrink()
        .min_w(0.0)
        .transition(Transition::none());
    let strikes: Vec<(usize, usize, Option<rune::Color>)> = line
        .runs
        .iter()
        .filter(|run| run.pen.strike)
        .map(|run| (run.start, run.end, Some(pen_color(run.pen, background))))
        .collect();
    if !strikes.is_empty() {
        body = body.strikes(strikes);
    }
    element.child(body)
}

/// How many cells an inclusive column span covers, as a float for a width: the `+ 1` is counted in
/// `u32` so a span ending at the last possible column cannot overflow a `u16`.
fn span_cells((start, end): (u16, u16)) -> f32 {
    (u32::from(end.saturating_sub(start)) + 1) as f32
}

/// The run's foreground, dimmed halfway to the background when the pen is faint, matching the
/// raster renderer.
fn pen_color(pen: Pen, background: rune::Color) -> rune::Color {
    if !pen.faint {
        return pen.fg;
    }
    let encode = rune::color::srgb_encode;
    let decode = rune::color::srgb_decode;
    let mix = |fg: f32, bg: f32| decode((encode(fg) + encode(bg)) / 2.0);
    rune::Color {
        r: mix(pen.fg.r, background.r),
        g: mix(pen.fg.g, background.g),
        b: mix(pen.fg.b, background.b),
        a: pen.fg.a,
    }
}

/// One built row and everything it was built from: its line, its style and geometry, and the
/// kit colours the row paints with. A later frame whose row is still all of these reuses the
/// element instead of cloning its text, rebuilding its spans and formatting its keys again.
struct CachedRow {
    line: Line,
    el: El,
    style: RowStyle,
    accent: rune::Color,
    base: rune::Color,
    blend: Option<rune::Color>,
}

impl CachedRow {
    fn fresh(&self, line: &Line, style: RowStyle, k: &Kit) -> bool {
        self.line == *line
            && self.style == style
            && self.accent == k.c.text_accent
            && self.base == k.c.text_base
            && self.blend == k.blend_over
    }

    fn build(name: String, line: &Line, style: RowStyle, k: &'static Kit) -> CachedRow {
        CachedRow {
            line: line.clone(),
            el: line_row(name, line, style, k),
            style,
            accent: k.c.text_accent,
            base: k.c.text_base,
            blend: k.blend_over,
        }
    }
}

/// The text renderer's built rows, keyed by row index like the streamed image's row cache: a
/// blink, a hover or a wheel rebuilds the view over lines that did not change, and only the
/// rows that changed are built again. The element carries its formatted keys with it, so a
/// reuse formats none of them.
#[derive(Default)]
pub(crate) struct RowCache {
    rows: Vec<Option<CachedRow>>,
    lead: Option<CachedRow>,
    trail: Option<CachedRow>,
}

impl RowCache {
    pub(crate) fn row(
        &mut self,
        index: usize,
        line: &Line,
        style: RowStyle,
        k: &'static Kit,
    ) -> El {
        if self.rows.len() <= index {
            self.rows.resize_with(index + 1, || None);
        }
        Self::cached(
            &mut self.rows[index],
            || format!("t{index}"),
            line,
            style,
            k,
        )
    }

    pub(crate) fn lead(&mut self, line: &Line, style: RowStyle, k: &'static Kit) -> El {
        Self::edge(&mut self.lead, "lead", line, style, k)
    }

    pub(crate) fn trail(&mut self, line: &Line, style: RowStyle, k: &'static Kit) -> El {
        Self::edge(&mut self.trail, "trail", line, style, k)
    }

    fn edge(
        slot: &mut Option<CachedRow>,
        name: &str,
        line: &Line,
        style: RowStyle,
        k: &'static Kit,
    ) -> El {
        Self::cached(slot, || name.to_owned(), line, style, k)
    }

    fn cached(
        slot: &mut Option<CachedRow>,
        name: impl FnOnce() -> String,
        line: &Line,
        style: RowStyle,
        k: &'static Kit,
    ) -> El {
        if let Some(cached) = slot.as_ref()
            && cached.fresh(line, style, k)
        {
            return cached.el.clone();
        }
        let built = CachedRow::build(name(), line, style, k);
        let el = built.el.clone();
        *slot = Some(built);
        el
    }
}

#[cfg(test)]
mod tests {
    use super::{pen_color, span_cells};
    use crate::grid::Pen;
    use rune::Color;

    #[test]
    fn a_span_at_the_last_column_counts_its_cells_without_overflow() {
        assert_eq!(span_cells((0, 0)), 1.0);
        assert_eq!(span_cells((4, 6)), 3.0);
        assert_eq!(span_cells((0, u16::MAX)), 65_536.0);
    }

    #[test]
    fn a_faint_pen_blends_halfway_to_the_background() {
        let pen = Pen {
            fg: Color::WHITE,
            faint: true,
            ..Pen::default()
        };
        let background = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let dim = pen_color(pen, background);
        assert!(dim.r < pen.fg.r && dim.r > background.r);
        assert_eq!(
            pen_color(
                Pen {
                    faint: false,
                    ..pen
                },
                background
            ),
            pen.fg
        );
    }
}

#[cfg(test)]
mod perf_tests {
    use super::*;
    use crate::Terminal;
    use crate::grid::{Frame, Highlight, Pen, Run, Shape};

    fn median_ms(mut samples: Vec<f64>) -> f64 {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }

    /// The text-row build at a fullscreened grid, unchanged and with one row rewritten per
    /// call: a cursor blink or a hover rebuilds the view over rows that did not change, and
    /// this is what that rebuild costs. Run with
    /// `cargo test --release -p rune-tty --features text-renderer perf_text_rows -- --ignored --nocapture`.
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_text_rows_unchanged() {
        use std::hint::black_box;
        use std::time::Instant;

        let k = rune_theme_opencode::kit(true);
        let (cols, rows) = (160u16, 48u16);
        let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
        let mut frame = Frame {
            cols,
            rows,
            ..Frame::default()
        };
        for row in 0..rows {
            let text: String = format!("{row:>4} {}", body.repeat(4))
                .chars()
                .take(cols as usize)
                .collect();
            let mut line = Line {
                text,
                ..Line::default()
            };
            line.runs.push(Run {
                start: 0,
                end: 4,
                cols: (0, 4),
                pen: Pen {
                    bold: true,
                    ..Pen::default()
                },
            });
            line.runs.push(Run {
                start: 5,
                end: 25,
                cols: (5, 25),
                pen: Pen {
                    bg: Some(rune::Color {
                        r: 0.2,
                        g: 0.3,
                        b: 0.5,
                        a: 1.0,
                    }),
                    ..Pen::default()
                },
            });
            line.runs.push(Run {
                start: 25,
                end: line.text.len(),
                cols: (25, cols),
                pen: Pen::default(),
            });
            line.shapes.push(Shape {
                col: 10,
                rect: [0.0, 0.4, 1.0, 0.6],
                fg: rune::Color::WHITE,
            });
            line.matches.push(Highlight {
                cols: (20, 25),
                current: row == 0,
            });
            if row % 3 == 0 {
                line.selection = Some((30, 35));
            }
            frame.lines.push(line);
        }
        frame.lead = frame.lines.first().cloned();
        frame.trail = frame.lines.last().cloned();
        frame.cursor = Some((6, rows - 1));
        let mut term = Terminal::default();
        term.cell = 7.6;
        term.line = 16.5;
        term.frame = frame;

        // Outside the timed region: the fixture, and a first build for any cache to fill.
        black_box(crate::surface::screen_of(&term, 2.0, k));
        let mut unchanged = Vec::new();
        for _ in 0..200 {
            let at = Instant::now();
            black_box(crate::surface::screen_of(&term, 2.0, k));
            unchanged.push(at.elapsed().as_secs_f64() * 1e3);
        }
        let mut mutated = Vec::new();
        for i in 0..200 {
            let row = i % usize::from(rows);
            term.frame.lines[row]
                .text
                .replace_range(0..5, &format!("{i:>5}"));
            let at = Instant::now();
            black_box(crate::surface::screen_of(&term, 2.0, k));
            mutated.push(at.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "text rows unchanged {cols}x{rows}: median {:.3} ms",
            median_ms(unchanged)
        );
        println!(
            "text rows one-row mutated {cols}x{rows}: median {:.3} ms",
            median_ms(mutated)
        );
    }
}
