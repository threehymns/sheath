//! The pane's cell: its size, read from the mono font itself, and the grid that size fits in
//! the rect the pane was laid out in. A drag reflows through the same measurement, so the shell
//! is always told the columns and rows the rows are drawn at.

use super::Terminal;

#[cfg_attr(not(has_engine), allow(dead_code))]
impl Terminal {
    /// Reads the cell from the mono font itself, the way a terminal does: the advance is the
    /// cell's width and the font's own line box its height, both rounded to whole device pixels.
    /// The theme's line height is a paragraph measure, taller than the glyphs, and a fractional
    /// cell puts every glyph edge on a fractional pixel, which leaves a hairline wherever two
    /// cell-filling glyphs (a block, a box rule) meet.
    ///
    /// It runs on every poll, over the style the rows are drawn with, so changing the font (or a
    /// window moving to a display at another scale) takes effect without a restart. A poll over
    /// the same style, scale and fonts as the last one reuses that measurement instead of
    /// shaping "M" again: the style (which carries the font family), the scale's bits and the
    /// text system's font epoch are the whole key, so a font gaining or losing a face is a new
    /// epoch and re-measures like a new style does.
    pub fn measure(&mut self, style: rune::TextStyle, scale: f32) {
        if self.fixed {
            return;
        }
        let natural = style.lh(0.0);
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let epoch = rune::text::font_epoch();
        if let Some((seen, scale_bits, seen_epoch, cell, line, _tracking)) = self.measured
            && seen == natural
            && scale_bits == scale.to_bits()
            && seen_epoch == epoch
        {
            self.scale = scale;
            self.cell = cell;
            self.line = line;
            #[cfg(any(feature = "text-renderer", not(has_engine)))]
            {
                self.tracking = _tracking;
            }
            return;
        }
        let advance = rune::text::advance("M", natural);
        let (_, box_height) = rune::text::measure("M", &[], natural, None);
        if advance <= 1.0 || box_height <= 4.0 {
            return;
        }
        self.scale = scale;
        self.cell = (advance * scale).round().max(1.0) / scale;
        self.line = (box_height * scale).round().max(1.0) / scale;
        // The shaper advances by the font's own width; tracking it to the pixel-aligned cell is
        // how the glyphs land on the same grid the pane draws and points at. Only the text
        // renderer shapes again, so the raster build does not carry it.
        let tracking = self.cell - advance;
        #[cfg(any(feature = "text-renderer", not(has_engine)))]
        {
            self.tracking = tracking;
        }
        self.measured = Some((
            natural,
            scale.to_bits(),
            epoch,
            self.cell,
            self.line,
            tracking,
        ));
    }

    /// The style the rows are drawn in: the font's own line box, tracked to the pixel-aligned
    /// cell so a glyph's advance and a cell are the same width.
    #[cfg(any(feature = "text-renderer", not(has_engine)))]
    pub fn text_style(&self, style: rune::TextStyle) -> rune::TextStyle {
        style.lh(self.line).tracking(self.tracking)
    }

    /// The screen's rect, from its layout. The grid is sized from it, so a pane drag reflows
    /// the shell as it moves.
    pub fn layout(&mut self, rect: [f32; 4], cell: f32) {
        self.rect = rect;
        if cell > 1.0 {
            self.cell = cell;
        }
    }

    pub fn grid_size(&self) -> (u16, u16) {
        let cols = (self.rect[2] / self.cell).floor();
        let rows = (self.rect[3] / self.line).floor();
        (cols.max(2.0) as u16, rows.max(1.0) as u16)
    }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::time::Instant;

    use super::Terminal;

    // Every poll measures the mono font again, over the same style and scale the last poll
    // used, so the advance and line-box measure of "M" run even when nothing that could
    // change the cell has changed. This times 100k `measure` calls with an unchanged style
    // and scale: the first call puts the font's cell in place, the warmup and every timed
    // call after it re-measure over those same inputs.
    //
    // Run with:
    //
    // ```sh
    // cargo test --release -p rune-tty --features text-renderer perf_measure_unchanged -- --ignored --nocapture --test-threads=1
    // ```
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_measure_unchanged() {
        let _fonts = rune::text::with_fonts(crate::FONTS, rune_theme_opencode::FAMILIES);
        let style = rune_theme_opencode::kit(true).ty.mono;
        let mut term = Terminal::default();
        term.measure(style, 2.0);
        assert!(
            term.cell > 1.0 && term.line > 4.0,
            "the bundled mono measured a cell: {}x{}",
            term.cell,
            term.line
        );
        let run = |term: &mut Terminal| {
            for _ in 0..100_000 {
                term.measure(style, 2.0);
            }
            black_box((term.cell, term.line));
        };
        run(&mut term);
        let mut samples = Vec::new();
        for _ in 0..5 {
            let at = Instant::now();
            run(&mut term);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "measure unchanged style/scale, 100k calls: median {:.3} ms, p95 {:.3} ms",
            samples[samples.len() / 2],
            samples[(samples.len() as f64 * 0.95) as usize]
        );
    }
}
