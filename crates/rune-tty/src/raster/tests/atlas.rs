//! Dropping every atlas cache at once (the cap in `Atlas::clear_if_over_cap`) must rebuild
//! exactly what a fresh atlas preloads: a stale slot index would resolve to the wrong glyph.

use crate::grid::{Frame, Line, Pen};
use crate::raster::atlas::Atlas;

use super::run;

type DrawnGlyph = (i32, i32, i32, u32, u32, Vec<u8>, bool);

/// Each cluster's placed glyphs as pixels, at one size and weight.
fn snapshot(atlas: &Atlas, clusters: &[&str]) -> Vec<Vec<DrawnGlyph>> {
    clusters
        .iter()
        .map(|cluster| {
            atlas
                .cluster(cluster, 16, false)
                .iter()
                .map(|placed| {
                    let glyph = atlas.glyph(placed.slot).expect("a placed slot resolves");
                    (
                        placed.x,
                        glyph.left,
                        glyph.top,
                        glyph.width,
                        glyph.height,
                        glyph.pixels.clone(),
                        glyph.color,
                    )
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_cleared_atlas_repreloads_like_a_fresh_one() {
    // An ASCII run, a combining sequence and a skin-tone emoji sequence: the shapes, the
    // rasterized images and the ASCII slots all have entries to drop.
    let text = "xé e\u{301}👍🏽y";
    let mut line = Line {
        text: text.to_owned(),
        ..Line::default()
    };
    line.runs.push(run(Pen::default(), (0, 6), 0, text.len()));
    let frame = Frame {
        cols: 6,
        rows: 1,
        lines: vec![line],
        ..Frame::default()
    };
    let clusters = ["x", "é", " ", "e\u{301}", "👍🏽", "y"];

    let mut fresh = Atlas::new();
    fresh.preload(&frame, 16, &[1]);
    let want = snapshot(&fresh, &clusters);
    assert!(
        want.iter().flatten().count() > 1,
        "the frame drew glyphs to compare"
    );

    let mut cleared = Atlas::new();
    cleared.preload(&frame, 16, &[1]);
    cleared.clear_caches();
    assert_eq!(
        cleared.cache_sizes(),
        (0, 0, 0, 0),
        "every cache is dropped with the glyphs their indices name"
    );
    cleared.preload(&frame, 16, &[1]);
    assert_eq!(
        snapshot(&cleared, &clusters),
        want,
        "re-preloading after a clear resolves to the fresh atlas's glyphs"
    );
}
