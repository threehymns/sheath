//! The terminal pane's error overlay over the streamed grid.

/// A link-open error overlays the streamed grid instead of replacing it with text.
#[cfg(all(
    feature = "terminal",
    not(target_arch = "wasm32"),
    not(feature = "text-renderer")
))]
#[test]
fn a_link_error_keeps_the_streamed_grid_visible() {
    use crate::tests::helpers::*;
    use rune_tty::grid::{Frame, Line};

    let dir = long_folder(4);
    let mut rt = runtime(app(&dir));
    let frame = Frame {
        cols: 20,
        rows: 2,
        lines: vec![Line {
            text: "hello".to_owned(),
            ..Line::default()
        }],
        ..Frame::default()
    };
    rt.state.term.show_for_test(frame);
    rt.state.term.error = Some("Couldn’t open the link.".to_owned());
    rt.invalidate();
    rt.frame(0.0);

    assert!(
        rt.presented("terminal-texture").is_some(),
        "the grid stays streamed beneath the error"
    );
    assert!(
        rt.find("terminal-error").is_some(),
        "the error is reported over the grid"
    );
}
