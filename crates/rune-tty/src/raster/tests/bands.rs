//! Narrow dirty rects: a partial paint uploads only the columns that changed, merged to at
//! most thirty-two rects, and the streamed image still equals a whole compose pixel for pixel.

use crate::grid::{Frame, Line, Pen};
use crate::raster::compose::{band_rects, changed_columns};
use crate::raster::{Raster, picture, streamed_for_test};

use super::{palette, run};

/// A line of plain text over every column of `cols`.
fn text_line(text: &str, cols: u16) -> Line {
    let mut line = Line {
        text: text.to_owned(),
        ..Line::default()
    };
    line.runs
        .push(run(Pen::default(), (0, cols), 0, text.len()));
    line
}

/// Streams `frame` through the test cache and compares it with a whole compose.
fn streamed_is_whole(frame: &Frame) {
    picture(frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    let (_, _, whole) = Raster::new()
        .compose(frame, 8.0, 16.0, 1.0, palette())
        .expect("an image");
    assert_eq!(streamed_for_test(), whole);
}

/// An echo at the last column changes only its neighbourhood, not the terminal's width.
#[test]
fn an_echo_at_the_end_of_a_line_only_widens_its_columns() {
    let cols = 20u16;
    let old = text_line(&"a".repeat(20), cols);
    let mut text = "a".repeat(20);
    text.replace_range(19..20, "b");
    let new = text_line(&text, cols);
    assert_eq!(changed_columns(Some(&old), Some(&new), cols), (18, 19));
}

/// A selection that appears mid-line widens only its own columns, plus one cell of spill.
#[test]
fn a_selection_change_mid_line_only_widens_its_columns() {
    let cols = 20u16;
    let old = text_line(&"a".repeat(20), cols);
    let mut new = old.clone();
    new.selection = Some((10, 12));
    assert_eq!(changed_columns(Some(&old), Some(&new), cols), (9, 13));
}

/// A wide character's second column belongs to its span, so changing the glyph at the edge
/// of a span uploads both cells it covers.
#[test]
fn a_wide_character_at_the_span_edge_includes_its_second_column() {
    let cols = 10u16;
    let mut old = text_line("ab|defghij", cols);
    old.wide.push(2);
    let mut new = text_line("abMdefghij", cols);
    new.wide.push(2);
    assert_eq!(changed_columns(Some(&old), Some(&new), cols), (1, 4));
}

/// Neighbouring bands with the same span merge into one rect, and merging the smallest gaps
/// brings an alternating screen under the rect cap: every changed band stays covered.
#[test]
fn band_rects_merge_and_cap() {
    assert_eq!(
        band_rects(&[1, 2, 3], &[(10, 50); 3], false, 200, 160, 16),
        vec![[10, 16, 40, 48]]
    );
    let bands: Vec<usize> = (0..100).map(|row| row * 2 + 1).collect();
    let rects = band_rects(&bands, &[(100, 140); 100], false, 400, 3200, 16);
    assert!(rects.len() <= 32, "rects capped: {}", rects.len());
    for &band in &bands {
        let y = band as u32 * 16;
        assert!(
            rects.iter().any(|rect| rect[1] <= y
                && y < rect[1] + rect[3]
                && rect[0] <= 100
                && 140 <= rect[0] + rect[2]),
            "band {band} covered"
        );
    }
    assert_eq!(
        band_rects(&[1], &[(0, 10)], true, 400, 320, 16),
        vec![[0, 0, 400, 320]],
        "a shifted buffer still copies whole"
    );
}

/// An echo at column 270 of a 274-column line streams exactly what a whole compose paints.
#[test]
fn a_streamed_echo_at_the_last_columns_matches_a_whole_compose() {
    let (cols, rows) = (274u16, 4u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        ..Frame::default()
    };
    for _ in 0..rows {
        frame
            .lines
            .push(text_line(&"x".repeat(cols as usize), cols));
    }
    streamed_is_whole(&frame);
    for (pos, ch) in [(270usize, "y"), (273, "z")] {
        let mut text = frame.lines[2].text.clone();
        text.replace_range(pos..pos + 1, ch);
        frame.lines[2] = text_line(&text, cols);
        frame.generation = frame.generation.wrapping_add(1);
        streamed_is_whole(&frame);
    }
}

/// A selection moving mid-line, then vanishing, streams the whole compose's pixels.
#[test]
fn a_streamed_selection_change_matches_a_whole_compose() {
    let (cols, rows) = (20u16, 2u16);
    let mut first = text_line(&"a".repeat(20), cols);
    first.selection = Some((3, 5));
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        lines: vec![first, text_line(&"b".repeat(20), cols)],
        ..Frame::default()
    };
    streamed_is_whole(&frame);
    for selection in [Some((10, 12)), None] {
        frame.lines[0].selection = selection;
        frame.generation = frame.generation.wrapping_add(1);
        streamed_is_whole(&frame);
    }
}

/// Changing the glyph a wide column holds, then unmarking it wide so the row's glyphs shift
/// a cell left, streams the whole compose's pixels.
#[test]
fn a_streamed_wide_change_matches_a_whole_compose() {
    let (cols, rows) = (12u16, 1u16);
    let mut old = text_line("ab|defghijkl", cols);
    old.wide.push(2);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        lines: vec![old],
        ..Frame::default()
    };
    streamed_is_whole(&frame);
    let mut wide = text_line("abMdefghijkl", cols);
    wide.wide.push(2);
    frame.lines[0] = wide;
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
    frame.lines[0] = text_line("abMdefghijkl", cols);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
}

/// A sprite moving a few cells, then leaving the screen, streams the whole compose: the
/// upload covers the union of the old and new boxes, removal included.
#[test]
fn a_streamed_sprite_move_matches_a_whole_compose() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let data = Arc::new(ImagePixels {
        width: 2,
        height: 2,
        rgba: [0u8, 255, 0, 255].repeat(4),
    });
    let placement = |x| Placement {
        image: 1,
        data: Arc::clone(&data),
        layer: ImageLayer::BelowText,
        z: 0,
        x,
        y: 0.0,
        w: 16.0,
        h: 16.0,
        source: [0, 0, 2, 2],
    };
    let (cols, rows) = (20u16, 3u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        lines: (0..rows)
            .map(|row| text_line(&format!("row {row}        "), cols))
            .collect(),
        images: vec![placement(80.0)],
        ..Frame::default()
    };
    streamed_is_whole(&frame);
    frame.images[0] = placement(96.0);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
    frame.images.clear();
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
}

/// Every other row of a tall screen changed: more bands than rects are allowed, so the
/// upload merges gaps, and still streams the whole compose's pixels.
#[test]
fn a_streamed_alternating_screen_matches_a_whole_compose() {
    let (cols, rows) = (8u16, 140u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        lines: (0..rows)
            .map(|row| text_line(&format!("r{row:<7}"), cols))
            .collect(),
        ..Frame::default()
    };
    streamed_is_whole(&frame);
    for (row, line) in frame.lines.iter_mut().enumerate() {
        if row % 2 == 0 {
            let mut text = line.text.clone();
            text.replace_range(7..8, "!");
            *line = text_line(&text, cols);
        }
    }
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
}
