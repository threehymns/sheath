//! The streamed image's composition: overscan rows, cell fills, shapes, washes, glyphs and
//! the size the pane streams. These compose directly and read the buffer, since the public
//! image is a `Pixels` the runtime uploads rather than bytes a test can inspect.

use super::*;
use crate::grid::{Pen, Run, Shape, UnderlineKind};

fn palette() -> Palette {
    Palette {
        bg: [0, 0, 0],
        selection: [255, 255, 255],
        search: [255, 255, 0],
    }
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    rgba[at..at + 4].try_into().unwrap()
}

fn run(pen: Pen, cols: (u16, u16), start: usize, end: usize) -> Run {
    Run {
        start,
        end,
        cols,
        pen,
    }
}

/// Whether the system has a colour emoji font, once the walk that finds it has landed. Tests
/// may wait for the walk where production never does — the atlas picks the face up on a
/// generation rebuild — so a glyph comparison reads the same faces in every atlas it builds,
/// and an emoji test still knows whether there is a font to draw with.
fn emoji_font_present() -> bool {
    crate::fonts::start();
    for _ in 0..3000 {
        if crate::fonts::generation() != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    crate::fonts::emoji_face().is_some()
}

/// The image carries the overscan rows in order: lead, the viewport, trail. A fractional
/// scroll hangs it one row up, so those are the rows that enter at the edges.
#[test]
fn the_texture_carries_a_row_above_and_below_the_viewport() {
    let mut red = Line::default();
    red.runs.push(run(
        Pen {
            bg: Some(rune::Color::WHITE),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut green = Line::default();
    green.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut blue = Line::default();
    blue.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 0.0,
                b: 1.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![green],
        lead: Some(red),
        trail: Some(blue),
        ..Frame::default()
    };
    let (width, height, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!((width, height), (20, 60), "one row of overscan each side");
    assert_eq!(pixel(&rgba, width, 0, 0), [255, 255, 255, 255], "lead");
    assert_eq!(pixel(&rgba, width, 0, 20)[1], 255, "viewport");
    assert_eq!(pixel(&rgba, width, 0, 40)[2], 255, "trail");
}

/// Kitty graphics placements are composited where the frame put them: the source rectangle
/// scaled into the box, clipped at the image's edges, and on the side of the background and
/// text its layer says — under the cell background, over it and under the text, or over both.
#[test]
fn images_are_drawn_at_their_place_size_and_layer() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let green = Arc::new(ImagePixels {
        width: 2,
        height: 2,
        rgba: [0u8, 255, 0, 255].repeat(4),
    });
    let placement = |layer, x, w| Placement {
        image: 1,
        data: Arc::clone(&green),
        layer,
        z: 0,
        x,
        y: 0.0,
        w,
        h: 20.0,
        source: [0, 0, 2, 2],
    };
    let mut frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![Line::default()],
        ..Frame::default()
    };
    frame
        .images
        .push(placement(ImageLayer::AboveText, 0.0, 10.0));
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    // One overscan row sits above the viewport, so the placement starts on row 20.
    assert_eq!(
        pixel(&rgba, width, 5, 20),
        [0, 255, 0, 255],
        "the first row"
    );
    assert_eq!(pixel(&rgba, width, 5, 39), [0, 255, 0, 255], "the last row");
    assert_eq!(pixel(&rgba, width, 5, 40), [0, 0, 0, 0], "below it");
    assert_eq!(pixel(&rgba, width, 5, 19), [0, 0, 0, 0], "above it");
    assert_eq!(pixel(&rgba, width, 12, 25), [0, 0, 0, 0], "past its width");

    // Half a cell off the left edge: the raster clips the part outside it instead of wrapping.
    frame.images.clear();
    frame
        .images
        .push(placement(ImageLayer::AboveText, -5.0, 10.0));
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        pixel(&rgba, width, 0, 25),
        [0, 255, 0, 255],
        "the visible left"
    );
    assert_eq!(
        pixel(&rgba, width, 6, 25),
        [0, 0, 0, 0],
        "past its right edge"
    );

    // The same image under the text: it paints over the cell background but under the text,
    // where an image over the text paints over both and one under the background paints under
    // the background.
    let mut line = Line::default();
    line.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 2),
        0,
        0,
    ));
    line.shapes.push(Shape {
        col: 1,
        rect: [0.0, 0.0, 1.0, 1.0],
        fg: rune::Color::WHITE,
    });
    frame.lines = vec![line];
    frame.images.clear();
    frame
        .images
        .push(placement(ImageLayer::BelowText, 0.0, 20.0));
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        pixel(&rgba, width, 5, 25),
        [0, 255, 0, 255],
        "the image wins over the background"
    );
    assert_eq!(
        pixel(&rgba, width, 15, 25),
        [255, 255, 255, 255],
        "the text wins over the image"
    );
    frame.images.clear();
    frame
        .images
        .push(placement(ImageLayer::BelowBackground, 0.0, 20.0));
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        pixel(&rgba, width, 5, 25),
        [255, 0, 0, 255],
        "the background wins over an image below it"
    );
    frame.images.clear();
    frame
        .images
        .push(placement(ImageLayer::AboveText, 0.0, 20.0));
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        pixel(&rgba, width, 15, 25),
        [0, 255, 0, 255],
        "the image wins over the text"
    );
}

/// A frame whose `lines` carries more rows than `rows` paints only the viewport's rows: the
/// extra lines are ignored, and a trail row does not make the diff paint a band past the image.
#[test]
fn a_frame_with_more_lines_than_rows_paints_only_its_rows() {
    let mut line = Line::default();
    line.runs.push(run(
        Pen {
            bg: Some(rune::Color::WHITE),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut extra = Line::default();
    extra.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut trail = Line::default();
    trail.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 0.0,
                b: 1.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![line.clone()],
        ..Frame::default()
    };
    picture(&frame, 10.0, 20.0, 1.0, palette()).expect("an image");
    frame.lines = vec![line, extra.clone(), extra];
    frame.trail = Some(trail);
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 10.0, 20.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (width, height, whole) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!((width, height), (20, 60));
    assert_eq!(
        pixel(&whole, width, 0, 20),
        [255, 255, 255, 255],
        "the viewport row"
    );
    assert_eq!(
        pixel(&whole, width, 0, 40),
        [0, 0, 255, 255],
        "the trail row"
    );
    assert_eq!(
        streamed, whole,
        "the streamed image matches a whole compose"
    );
}

/// A frame that loses rows after an overfilled one clears the removed row instead of keeping
/// its cached pixels.
#[test]
fn an_underfilled_frame_clears_rows_removed_from_an_overfilled_one() {
    let mut first = Line::default();
    first.runs.push(run(
        Pen {
            bg: Some(rune::Color::WHITE),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut second = Line::default();
    second.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 1),
        0,
        0,
    ));
    let mut frame = Frame {
        cols: 2,
        rows: 2,
        lines: vec![first.clone(), second.clone(), second],
        ..Frame::default()
    };
    picture(&frame, 10.0, 20.0, 1.0, palette()).expect("an image");
    frame.lines = vec![first];
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 10.0, 20.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (width, height, whole) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!((width, height), (20, 80));
    assert_eq!(
        pixel(&whole, width, 0, 40),
        [0, 0, 0, 0],
        "the removed row is transparent in a whole compose"
    );
    assert_eq!(
        streamed, whole,
        "the streamed image matches a whole compose"
    );
}

/// Cell backgrounds and shapes are drawn to the cell's device-pixel edges, so neighbouring
/// cells tile instead of leaving a seam.
#[test]
fn a_shape_and_a_background_cover_their_cells() {
    let mut line = Line {
        text: "  ".to_owned(),
        ..Line::default()
    };
    line.runs.push(run(
        Pen {
            bg: Some(rune::Color {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            }),
            ..Pen::default()
        },
        (0, 2),
        0,
        2,
    ));
    line.shapes.push(Shape {
        col: 1,
        rect: [0.5, 0.5, 1.0, 1.0],
        fg: rune::Color::WHITE,
    });
    let frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![line],
        ..Frame::default()
    };
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(pixel(&rgba, width, 0, 20)[1], 255, "the run's background");
    assert_eq!(
        pixel(&rgba, width, 15, 30),
        [255, 255, 255, 255],
        "the shape's lower-right quadrant"
    );
    assert_eq!(
        pixel(&rgba, width, 5, 25)[1],
        255,
        "and it leaves the rest of the cell to the background"
    );
}

/// The selection is a wash over the cell beneath it. The cursor is an element of the view drawn
/// over the grid, so the image leaves its cell untouched.
#[test]
fn the_selection_is_a_wash_over_the_cell() {
    let mut line = Line {
        text: "  ".to_owned(),
        ..Line::default()
    };
    line.selection = Some((0, 0));
    let frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![line],
        cursor: Some((1, 0)),
        ..Frame::default()
    };
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        pixel(&rgba, width, 2, 22),
        [61, 61, 61, 255],
        "the selection's 24% wash over the pane's fill"
    );
    assert_eq!(
        pixel(&rgba, width, 12, 22),
        [0, 0, 0, 0],
        "the cursor's cell is left transparent for the view to draw"
    );
}

/// A glyph is drawn in its run's colour, inside the row it belongs to.
#[test]
fn a_glyph_is_drawn_in_its_run_colour() {
    let mut line = Line {
        text: "M".to_owned(),
        ..Line::default()
    };
    line.runs.push(run(
        Pen {
            fg: rune::Color {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            ..Pen::default()
        },
        (0, 1),
        0,
        1,
    ));
    let frame = Frame {
        cols: 2,
        rows: 1,
        lines: vec![line],
        ..Frame::default()
    };
    let (width, height, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    let lit = (20..60)
        .flat_map(|y| (0..20).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(&rgba, width, x, y)[0] > 0)
        .count();
    assert!(lit > 20, "the glyph covers pixels: {lit}");
    assert!(
        (0..20).all(|y| (0..width).all(|x| pixel(&rgba, width, x, y) == [0, 0, 0, 0])),
        "but not the overscan row above it"
    );
    assert_eq!(height, 60);
}

/// SGR 4's underline styles draw what they ask for, in the colour SGR 58 gave them: a doubled
/// rule, dashes with gaps, or the saw a spell checker's squiggle is made of.
#[test]
fn underline_styles_are_drawn_as_the_style_and_colour_they_ask_for() {
    let red = rune::Color {
        r: 1.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    let compose = |kind: UnderlineKind| {
        let mut line = Line {
            text: "  ".to_owned(),
            ..Line::default()
        };
        line.runs.push(run(
            Pen {
                underline: kind,
                underline_color: Some(red),
                ..Pen::default()
            },
            (0, 2),
            0,
            2,
        ));
        let frame = Frame {
            cols: 2,
            rows: 1,
            lines: vec![line],
            ..Frame::default()
        };
        Raster::new()
            .compose(&frame, 10.0, 20.0, 1.0, palette())
            .expect("an image")
    };
    // The viewport row's band starts one overscan row down: the baseline is at 16 in the row,
    // and the rule one thickness below that.
    let under = 20 + 17;
    let (width, _, single) = compose(UnderlineKind::Single);
    assert_eq!(
        pixel(&single, width, 5, under),
        [255, 0, 0, 255],
        "a single rule sits under the baseline, in SGR 58's colour"
    );
    let (_, _, double) = compose(UnderlineKind::Double);
    assert_eq!(pixel(&double, width, 5, under), [255, 0, 0, 255]);
    assert_eq!(
        pixel(&double, width, 5, under + 2),
        [255, 0, 0, 255],
        "the second rule is a gap below the first"
    );
    assert_eq!(
        pixel(&double, width, 5, under + 1),
        [0, 0, 0, 0],
        "and the gap stays empty"
    );
    let (_, _, dotted) = compose(UnderlineKind::Dotted);
    assert_eq!(pixel(&dotted, width, 5, under), [255, 0, 0, 255]);
    assert_eq!(
        pixel(&dotted, width, 6, under),
        [0, 0, 0, 0],
        "a dot is followed by a gap"
    );
    let (_, _, curly) = compose(UnderlineKind::Curly);
    assert_eq!(pixel(&curly, width, 0, under), [255, 0, 0, 255]);
    assert_eq!(
        pixel(&curly, width, 1, under + 2),
        [255, 0, 0, 255],
        "the squiggle steps down on the next column"
    );
}

/// The streamed image is sized to the grid and its two overscan rows, and a same-pane
/// frame replaces it in place.
#[test]
fn picture_sets_the_streamed_image_to_the_grid_size() {
    let frame = Frame {
        cols: 4,
        rows: 2,
        lines: vec![Line::default(), Line::default()],
        ..Frame::default()
    };
    let image = picture(&frame, 8.0, 16.0, 2.0, palette()).expect("an image");
    assert_eq!(image.size(), (4 * 16, (2 + 2) * 32));
    let wider = Frame {
        cols: 5,
        rows: 3,
        lines: vec![Line::default(); 3],
        ..Frame::default()
    };
    let image = picture(&wider, 8.0, 16.0, 2.0, palette()).expect("an image");
    assert_eq!(image.size(), (5 * 16, (3 + 2) * 32));
}

/// Two panes on screen stream two images. A cache they shared would hand them one `Pixels` and
/// diff each pane against the frame the other painted, which is a split whose cards both show the
/// last frame written and freeze there.
#[test]
fn two_terminals_stream_their_own_images() {
    let screen = |cols: u16| Frame {
        cols,
        rows: 2,
        lines: vec![Line::default(), Line::default()],
        ..Frame::default()
    };
    let mut left = crate::Terminal::default();
    left.cell = 8.0;
    left.line = 16.0;
    left.frame = screen(4);
    let mut right = crate::Terminal::default();
    right.cell = 8.0;
    right.line = 16.0;
    right.frame = screen(6);
    let a = left.picture(1.0, palette()).expect("an image");
    let b = right.picture(1.0, palette()).expect("an image");
    // One image between them would have been resized by whichever pane painted last.
    assert_eq!(
        a.size(),
        (4 * 8, (2 + 2) * 16),
        "the left pane keeps its own image"
    );
    assert_eq!(
        b.size(),
        (6 * 8, (2 + 2) * 16),
        "the right pane keeps its own image"
    );
}

/// A wide character covers two columns, so the glyph drawn after it starts two cells along. The
/// frame's own record of the wide columns is what the painter advances by; this row marks a
/// narrow glyph wide on purpose, so the test does not depend on a face that installs a CJK one.
#[test]
fn the_cell_after_a_wide_character_is_drawn_at_its_own_column() {
    let mut line = Line {
        text: "l|".to_owned(),
        ..Line::default()
    };
    line.wide.push(0);
    line.runs.push(run(Pen::default(), (0, 3), 0, 2));
    let frame = Frame {
        cols: 4,
        rows: 1,
        lines: vec![line],
        ..Frame::default()
    };
    let (width, _, rgba) = Raster::new()
        .compose(&frame, 10.0, 20.0, 1.0, palette())
        .expect("an image");
    // The viewport is the band below the overscan row: row one of three.
    let ink = |x0: u32, x1: u32| {
        (20..40)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(&rgba, width, x, y)[3] > 0)
            .count()
    };
    assert_eq!(
        ink(10, 20),
        0,
        "the wide character's second column stays empty"
    );
    assert!(
        ink(20, 30) > 0,
        "the glyph after it is drawn in the cell two columns along"
    );
}

mod atlas;
mod bench;
mod emoji;
mod scroll;

/// An image whose pixel count or byte length overflows refuses the geometry instead of
/// wrapping to a short buffer.
#[test]
fn image_byte_lengths_refuse_overflowing_geometry() {
    assert_eq!(image_bytes(4, 5), Some(80));
    assert_eq!(image_bytes(u32::MAX, u32::MAX), None);
}
