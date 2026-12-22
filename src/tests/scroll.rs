use super::helpers::*;
use crate::app::App;
use rune::Runtime;

#[test]
fn a_drag_over_the_preview_pushes_the_preview_not_the_list() {
    let dir = long_folder(40);
    std::fs::write(
        dir.path().join("big.txt"),
        "a line of preview text\n".repeat(600),
    )
    .unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:big.txt");
    rt.state.settle_read();
    rt.frame(0.1);
    let [px, py, _, ph] = rt
        .presented("preview-scroll")
        .expect("the preview is on screen")
        .0;
    let preview_top = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|text| text.contains("a line of preview text"))
            })
            .expect("the preview text is on screen")
            .rect[1]
    };
    let list_before = scroll_offset(&rt);
    let preview_before = preview_top(&rt);
    let (x0, y0) = name_point(&rt, "f:big.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(px + 20.0, py + ph - 2.0);
    rt.frame(0.05);
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    let preview_after = preview_top(&rt);
    rt.pointer_up(px + 20.0, py + ph - 2.0);
    rt.frame(0.1);
    assert!(
        preview_after < preview_before - 1.0,
        "the drag at the preview's bottom edge scrolled it: {preview_before} -> {preview_after}"
    );
    assert_eq!(
        scroll_offset(&rt),
        list_before,
        "the list stayed where it was"
    );
}

#[test]
fn a_narrower_window_reveals_the_focused_tile_under_the_new_columns() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    let columns = rt.state.grid_columns();
    rt.state.select_id("f:file59.txt");
    rt.frame(0.1);
    assert_eq!(scroll_offset(&rt), 0.0, "the viewport starts at the top");

    rt.set_viewport((640.0, 760.0), 2.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    assert_ne!(
        rt.state.grid_columns(),
        columns,
        "the narrower window reflows the grid"
    );
    assert_eq!(rt.state.listing.focused(), Some("f:file59.txt"));
    assert!(
        scroll_offset(&rt) > 0.0,
        "the width change scrolled to the focused tile's new row"
    );
    assert!(
        rt.find("f:file59.txt").is_some(),
        "the width change reveals the focused tile at its new row"
    );
}
