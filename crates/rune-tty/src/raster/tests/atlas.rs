//! A size change clears the atlas wholesale: returning to a cleared size re-rasterizes it, and
//! every cluster and ASCII byte resolves to the same pixels a fresh atlas draws at that size.
//! Dropping every atlas cache at once (the cap in `Atlas::clear_if_over_cap`) must likewise
//! rebuild exactly what a fresh atlas preloads: a stale slot index would resolve to the wrong
//! glyph.

use crate::grid::{Frame, Line, Pen};
use crate::raster::atlas::{Atlas, Glyph};

use super::{emoji_font_present, run};

/// One glyph resolved through its slot, as pixels a test can compare across atlases.
type Pixels = Option<(i32, i32, u32, u32, bool, Vec<u8>)>;

fn glyph_pixels(glyph: Option<&Glyph>) -> Pixels {
    glyph.map(|glyph| {
        (
            glyph.left,
            glyph.top,
            glyph.width,
            glyph.height,
            glyph.color,
            glyph.pixels.clone(),
        )
    })
}

fn cluster_pixels(atlas: &Atlas, cluster: &str, size: u32, bold: bool) -> Vec<(i32, Pixels)> {
    atlas
        .cluster(cluster, size, bold)
        .iter()
        .map(|placed| (placed.x, glyph_pixels(atlas.glyph(placed.slot))))
        .collect()
}

fn ascii_pixels(atlas: &Atlas, byte: u8, size: u32, bold: bool) -> Pixels {
    glyph_pixels(
        atlas
            .ascii_glyph(byte, size, bold)
            .and_then(|slot| atlas.glyph(slot)),
    )
}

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
    // Settle the emoji walk before either atlas is built, so both see the same faces.
    let _ = emoji_font_present();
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
        (0, 0, 0, 0, 0, 0, 0),
        "every size-held cache is dropped with the glyphs their indices name"
    );
    assert_eq!(
        cleared.shaped_clusters(),
        0,
        "and so are the shaped clusters"
    );
    cleared.preload(&frame, 16, &[1]);
    assert_eq!(
        snapshot(&cleared, &clusters),
        want,
        "re-preloading after a clear resolves to the fresh atlas's glyphs"
    );
}

/// Preloading at size A, then B, then A again resolves exactly as a fresh atlas at A does:
/// bold and regular ASCII, a non-ASCII cluster, a colour emoji sequence, and bytes and
/// clusters no face draws. A stale slot index left by the size change would resolve to the
/// wrong glyph, or to none, and fail the comparison.
#[test]
fn returning_to_a_cleared_size_resolves_as_a_fresh_atlas() {
    // Settle the emoji walk before either atlas is built, so both see the same faces.
    let _ = emoji_font_present();
    let (a, b) = (16, 24);
    let bold = "M!";
    let plain = "ab ";
    let rest = "caf\u{e9} \u{1f44d}\u{1f3fd}";
    let text = format!("{bold}{plain}{rest}");
    let mut line = Line {
        text,
        ..Line::default()
    };
    let plain_at = bold.len();
    let rest_at = plain_at + plain.len();
    line.runs.push(run(
        Pen {
            bold: true,
            ..Pen::default()
        },
        (0, 2),
        0,
        plain_at,
    ));
    line.runs
        .push(run(Pen::default(), (2, 5), plain_at, rest_at));
    line.runs
        .push(run(Pen::default(), (5, 12), rest_at, line.text.len()));
    let frame = Frame {
        cols: 16,
        rows: 1,
        lines: vec![line],
        ..Frame::default()
    };
    let bands = [1];

    let mut cycled = Atlas::new();
    cycled.preload(&frame, a, &bands);
    cycled.preload(&frame, b, &bands);
    assert!(
        cycled.cluster("M", a, true).is_empty(),
        "size A's clusters are gone once B is preloaded"
    );
    assert_eq!(
        cycled.ascii_glyph(b'M', a, true),
        None,
        "and so are its ASCII sets"
    );
    cycled.preload(&frame, a, &bands);

    let mut fresh = Atlas::new();
    fresh.preload(&frame, a, &bands);
    assert!(
        fresh.ascii_glyph(b'M', a, true).is_some(),
        "the bold ASCII glyph the comparison reads is drawn"
    );
    for bold in [true, false] {
        for cluster in ["M", "!", "a", "b", "\u{e9}", "\u{1f44d}\u{1f3fd}"] {
            assert_eq!(
                cluster_pixels(&cycled, cluster, a, bold),
                cluster_pixels(&fresh, cluster, a, bold),
                "cluster {cluster:?} bold={bold} resolves as fresh"
            );
        }
        // `\u{10fffe}` is unassigned: whatever a face makes of it, both atlases must agree.
        assert_eq!(
            cluster_pixels(&cycled, "\u{10fffe}", a, bold),
            cluster_pixels(&fresh, "\u{10fffe}", a, bold),
            "an unassigned cluster bold={bold} resolves as fresh"
        );
        for byte in [b'M', b'!', b'a', b'b', b' '] {
            assert_eq!(
                ascii_pixels(&cycled, byte, a, bold),
                ascii_pixels(&fresh, byte, a, bold),
                "byte {byte} bold={bold} resolves as fresh"
            );
        }
        assert_eq!(
            cycled.ascii_glyph(1, a, bold),
            fresh.ascii_glyph(1, a, bold),
            "a byte never preloaded stays unloaded, bold={bold}"
        );
    }
    if crate::fonts::emoji_face().is_some() {
        assert!(
            !fresh.cluster("\u{1f44d}\u{1f3fd}", a, false).is_empty(),
            "the emoji sequence the comparison reads is drawn"
        );
    }
}
