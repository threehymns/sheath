//! The streamed image across a scroll: the bands it moves are the pixels a whole compose would
//! paint in their place.

use crate::grid::{Frame, Line, Pen};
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

/// A frame whose placement did not change keeps the image's pixels: only the band whose text
/// changed is painted again, and the image is composited under or over that band the way a whole
/// compose would. This is what a video that only redraws its own overlay costs.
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

    // The next frame carries the same placement, built from the same pixels, with one row of
    // text rewritten: the other rows keep the pixels they were painted with.
    frame.lines[1] = text_line("cccc", cols);
    frame.generation = frame.generation.wrapping_add(1);
    picture(&frame, 8.0, 16.0, 1.0, palette()).expect("an image");
    let streamed = streamed_for_test();
    let (_, _, whole) = Raster::new()
        .compose(&frame, 8.0, 16.0, 1.0, palette())
        .expect("an image");
    assert_eq!(streamed, whole, "the band is painted over the same image");
}

/// A changed placement streams the pixels a whole compose would paint, repainting only the bands
/// its old and new boxes cover: a new image at the same place, a move, and a move offscreen
/// (which paints nothing but still updates the cached placements).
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
    let mut streamed_is_whole = |frame: &Frame| {
        picture(frame, 8.0, 16.0, 1.0, palette()).expect("an image");
        let (_, _, whole) = Raster::new()
            .compose(frame, 8.0, 16.0, 1.0, palette())
            .expect("an image");
        assert_eq!(streamed_for_test(), whole);
    };
    streamed_is_whole(&frame);

    // A new video frame at the same place, under the text.
    frame.images[0] = placement(solid([255, 0, 0, 255]), 0.0, ImageLayer::BelowText);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    // The sprite moves down a row and above the text.
    frame.images[0] = placement(
        Arc::clone(&frame.images[0].data),
        16.0,
        ImageLayer::AboveText,
    );
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    // Offscreen, then further offscreen with new pixels: nothing is painted, the cached
    // placements still advance, and coming back onscreen is still a whole-compose match.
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

/// A scrolled frame streams the pixels a whole compose would paint. A scroll keeps every row it
/// was showing, one band over: the image moves those pixels instead of painting them again, and
/// this is the test that the ones it moves are the ones that belong there.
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
        // The wheel crosses a row in both directions: down the history, then back toward the
        // shell's newest line, with a fresh line entering at the edge each time.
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

/// A scrolled frame with both overscan rows carrying lines streams every band it moved.
/// The smooth-wheel path refetches both edge rows, so a step paints only the band that
/// entered at an edge while every interior band moved in the retained buffer; copying
/// only the painted bands' span would leave the stale pixels in the streamed image.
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

    // One band down into history: a fresh line enters above, every other band is the
    // one below it in the old image, and the old last row becomes the trail.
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

    // And one band back up: the rows return to their places and a fresh trail enters.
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

/// A step of several rows turns the retained ring by that many bands; the frames after it —
/// a one-row echo staged out of the turned ring, and a placement landing on it — still
/// stream the pixels a whole compose would paint.
#[test]
fn a_multi_row_step_and_the_frames_after_it_stream_the_whole_pixels() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let (cols, rows) = (20u16, 6u16);
    let mut frame = Frame {
        cols,
        rows,
        generation: 1,
        ..Frame::default()
    };
    for row in 0..rows {
        frame.lines.push(text_line(&format!("row {row}"), cols));
    }
    let mut streamed_is_whole = |frame: &Frame| {
        picture(frame, 8.0, 16.0, 1.0, palette()).expect("an image");
        let (_, _, whole) = Raster::new()
            .compose(frame, 8.0, 16.0, 1.0, palette())
            .expect("an image");
        assert_eq!(streamed_for_test(), whole);
    };
    streamed_is_whole(&frame);

    // Three rows at once: the ring turns three bands and the entering bands paint.
    for fresh in 0..3 {
        frame.lines.remove(0);
        frame.lines.push(text_line(&format!("new {fresh}"), cols));
    }
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    // One row rewritten while the ring is turned: its band is staged back into logical
    // order for the streamed image, and the rest keep theirs.
    frame.lines[2] = text_line("echo", cols);
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);

    // A placement lands on the turned ring: the ring is linearized for it, and a text
    // scroll under it diffs band by band as before.
    let green = Arc::new(ImagePixels {
        width: 2,
        height: 2,
        rgba: [0u8, 255, 0, 255].repeat(4),
    });
    frame.images.push(Placement {
        image: 1,
        data: green,
        layer: ImageLayer::AboveText,
        z: 0,
        x: 0.0,
        y: 0.0,
        w: 40.0,
        h: 32.0,
        source: [0, 0, 2, 2],
    });
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
    frame.lines.remove(0);
    frame.lines.push(text_line("under", cols));
    frame.generation = frame.generation.wrapping_add(1);
    streamed_is_whole(&frame);
}
