#![cfg(any(feature = "text-renderer", not(has_engine)))]

use crate::grid::{Line, UnderlineKind};
use rune::{El, Span, Transition, el, text};
use rune_kit::Kit;

/// The style, geometry and kit colours one row is built at.
#[derive(Clone, Copy)]
pub(crate) struct RowStyle {
    pub(crate) mono: rune::TextStyle,
    pub(crate) cell: f32,
    pub(crate) height: f32,
    pub(crate) scale: f32,
    pub(crate) k: &'static Kit,
}

pub(crate) fn line_row(name: String, line: &Line, style: RowStyle) -> El {
    let RowStyle {
        mono,
        cell,
        height,
        scale,
        k,
    } = style;
    let mut element = el()
        .key(name)
        .w_full()
        .h(height)
        .transition(Transition::none());
    for mark in &line.matches {
        let width = f32::from(mark.cols.1.saturating_sub(mark.cols.0) + 1) * cell;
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
        let width = f32::from(end.saturating_sub(start) + 1) * cell;
        element = element.child(
            el().key("selected")
                .absolute(f32::from(start) * cell, 0.0)
                .w(width)
                .h(height)
                .transition(Transition::none())
                .fill(k.alpha(k.c.text_accent, 0.24)),
        );
    }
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
    let snap_x =
        |col: u16, fraction: f32| ((f32::from(col) + fraction) * cell * scale).round() / scale;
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
        default = run.pen.fg;
        spans.push(Span {
            start: run.start as u32,
            end: run.end as u32,
            weight: run.pen.bold.then_some(700.0),
            mono: true,
            size: None,
            color: Some(run.pen.fg),
            bg: None,
            bg_pad: 0.0,
            underline: (run.pen.underline != UnderlineKind::None)
                .then(|| run.pen.underline_color.unwrap_or(run.pen.fg)),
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
        .map(|run| (run.start, run.end, Some(run.pen.fg)))
        .collect();
    if !strikes.is_empty() {
        body = body.strikes(strikes);
    }
    element.child(body)
}

struct CachedRow {
    line: Line,
    el: El,
    style: RowStyle,
    accent: rune::Color,
    base: rune::Color,
    blend: Option<rune::Color>,
}

impl CachedRow {
    fn fresh(&self, line: &Line, style: RowStyle) -> bool {
        self.line == *line
            && self.style.mono == style.mono
            && self.style.cell == style.cell
            && self.style.height == style.height
            && self.style.scale == style.scale
            && self.accent == style.k.c.text_accent
            && self.base == style.k.c.text_base
            && self.blend == style.k.blend_over
    }

    fn build(name: String, line: &Line, style: RowStyle) -> CachedRow {
        CachedRow {
            line: line.clone(),
            el: line_row(name, line, style),
            style,
            accent: style.k.c.text_accent,
            base: style.k.c.text_base,
            blend: style.k.blend_over,
        }
    }
}

#[derive(Default)]
pub(crate) struct RowCache {
    rows: Vec<Option<CachedRow>>,
    lead: Option<CachedRow>,
    trail: Option<CachedRow>,
}

impl RowCache {
    pub(crate) fn row(&mut self, index: usize, line: &Line, style: RowStyle) -> El {
        if self.rows.len() <= index {
            self.rows.resize_with(index + 1, || None);
        }
        if let Some(cached) = &self.rows[index]
            && cached.fresh(line, style)
        {
            return cached.el.clone();
        }
        let built = CachedRow::build(format!("t{index}"), line, style);
        let el = built.el.clone();
        self.rows[index] = Some(built);
        el
    }

    pub(crate) fn lead(&mut self, line: &Line, style: RowStyle) -> El {
        Self::edge(&mut self.lead, "lead", line, style)
    }

    pub(crate) fn trail(&mut self, line: &Line, style: RowStyle) -> El {
        Self::edge(&mut self.trail, "trail", line, style)
    }

    fn edge(slot: &mut Option<CachedRow>, name: &str, line: &Line, style: RowStyle) -> El {
        if let Some(cached) = slot.as_ref()
            && cached.fresh(line, style)
        {
            return cached.el.clone();
        }
        let built = CachedRow::build(name.to_owned(), line, style);
        let el = built.el.clone();
        *slot = Some(built);
        el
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
