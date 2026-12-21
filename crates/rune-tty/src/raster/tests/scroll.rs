use crate::grid::{Frame, Line, Pen};
use crate::raster::{Raster, picture, streamed_for_test};

use super::{palette, run};

fn text_line(text: &str, cols: u16) -> Line {
    let mut line = Line {
        text: text.to_owned(),
        ..Line::default()
    };
    line.runs
        .push(run(Pen::default(), (0, cols), 0, text.len()));
    line
}

#[test]
fn an_unchanged_image_is_composited_under_the_band_that_changed() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let pixels = Arc::new(ImagePixels {
        width: 2,
        height: 2,
        rgba: [0u8, 255, 0, 255].repeat(4),
    });
    let placement = Placement {
        image: 1,
        data: Arc::clone(&pixels),
        layer: ImageLayer::AboveText,
        z: 0,
        x: 0.0,
        y: 0.0,
        w: 40.0,
        h: 32.0,
        source: [0, 0, 2, 2],
    };
    let (cols, rows) = (5u16, 2u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        ..Frame::default()
    };
    frame.lines.push(text_line("aaaa", cols));
    frame.lines.push(text_line("bbbb", cols));
    frame.images.push(placement);
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");

    frame.lines[1] = text_line("cccc", cols);
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (_, _, whole) = Raster::new()
        .compose(&frame, 8.0, 16.0, 1.0, palette())
        .expect("an image");
    assert_eq!(streamed, whole, "the band is painted over the same image");
}

#[test]
fn a_changed_image_repaints_only_the_bands_it_covers() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let solid = |rgba: [u8; 4]| {
        Arc::new(ImagePixels {
            width: 2,
            height: 2,
            rgba: rgba.repeat(4),
        })
    };
    let green = solid([0, 255, 0, 255]);
    let placement = |data, y, layer| Placement {
        image: 1,
        data,
        layer,
        z: 0,
        x: 0.0,
        y,
        w: 40.0,
        h: 32.0,
        source: [0, 0, 2, 2],
    };
    let (cols, rows) = (5u16, 2u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        lines: vec![text_line("aaaa", cols), text_line("bbbb", cols)],
        images: vec![placement(Arc::clone(&green), 0.0, ImageLayer::BelowText)],
        ..Frame::default()
    };
    let streamed_is_whole = |frame: &Frame| {
        picture(frame, 8.0, 16.0, 1.0, palette()).expect("an image");
        let (_, _, whole) = Raster::new()
            .compose(frame, 8.0, 16.0, 1.0, palette())
            .expect("an image");
        assert_eq!(streamed_for_test(), whole);
    };
    streamed_is_whole(&frame);

    frame.images[0] = placement(solid([255, 0, 0, 255]), 0.0, ImageLayer::BelowText);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    frame.images[0] = placement(
        Arc::clone(&frame.images[0].data),
        16.0,
        ImageLayer::AboveText,
    );
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    frame.images[0].y = 1000.0;
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
    frame.images[0] = placement(solid([0, 0, 255, 255]), 2000.0, ImageLayer::AboveText);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
    frame.images[0].y = 0.0;
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
}

#[test]
fn a_scrolled_frame_streams_the_pixels_a_whole_compose_would() {
    let (cols, rows) = (20u16, 6u16);
    let mut frame = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    for row in 0..rows {
        frame.lines.push(text_line(&format!("row {row}"), cols));
    }
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    for step in 0..4 {
        if step % 2 == 0 {
            frame.lines.remove(0);
            frame.lines.push(text_line(&format!("new {step}"), cols));
        } else {
            frame.lines.pop();
            frame
                .lines
                .insert(0, text_line(&format!("new {step}"), cols));
        }
        frame.generation = frame.generation.wrapping_add(1);
        let streamed = picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
        let (width, height) = streamed.size();
        assert_eq!(
            (width, height),
            (u32::from(cols) * 8, (u32::from(rows) + 2) * 16),
            "step {step}: the grid and its overscan rows"
        );
        let pixels = streamed_for_test();
        let (_, _, whole) = Raster::new()
            .compose(&frame, 8.0, 16.0, 1.0, palette())
            .expect("an image");
        assert_eq!(
            pixels, whole,
            "step {step}: the shifted image is the composed one"
        );
    }
}

#[test]
fn a_scrolled_frame_with_lead_and_trail_streams_every_moved_band() {
    let (cols, rows) = (20u16, 6u16);
    let lead = text_line("above 0", cols);
    let lines: Vec<Line> = (0..rows)
        .map(|row| text_line(&format!("row {row}"), cols))
        .collect();
    let mut frame = Frame {
        cols,
        rows,
        lead: Some(lead.clone()),
        trail: Some(text_line("below 0", cols)),
        lines: lines.clone(),
        ..Frame::default()
    };
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");

    let mut scrolled = lines[..lines.len() - 1].to_vec();
    scrolled.insert(0, lead);
    frame.lead = Some(text_line("above 1", cols));
    frame.trail = Some(lines[rows as usize - 1].clone());
    frame.lines = scrolled;
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (_, _, whole) = Raster::new()
        .compose(&frame, 8.0, 16.0, 1.0, palette())
        .expect("an image");
    assert_eq!(
        streamed, whole,
        "down one band: every moved band is streamed"
    );

    frame.lead = Some(text_line("above 0", cols));
    frame.trail = Some(text_line("below 1", cols));
    frame.lines = lines;
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (_, _, whole) = Raster::new()
        .compose(&frame, 8.0, 16.0, 1.0, palette())
        .expect("an image");
    assert_eq!(streamed, whole, "up one band: every moved band is streamed");
}
