//! The completion panel the footer's field floats over the rows: one line per name, folder names
//! ending in a separator, the row the keyboard moved to filled. A press takes the name and gives
//! the field the keyboard back.

use crate::app::App;
use crate::app::pick::Pick;
use rune::{Cursor, DragAutoScroll, El, ScrollSpec, col, el, row, text};
use rune_kit::Kit;

pub(super) fn panel(pick: &Pick, k: &Kit) -> El {
    let mut list = col()
        .key("pick-suggest-list")
        .w_full()
        .gap(1.0)
        .px(6.0)
        .py(6.0);
    for (at, suggestion) in pick.suggestions.iter().enumerate() {
        let mut name = suggestion.name.clone();
        if suggestion.dir {
            name.push(std::path::MAIN_SEPARATOR);
        }
        let active = pick.suggestion_highlight() == Some(at);
        let mut line = row()
            .key(format!("pick-suggest-{at}"))
            .role("option")
            .label(name.clone())
            // An option's selected state is what a screen reader reads for the row the arrows
            // moved to, as the settings search results expose theirs.
            .checked(active)
            .w_full()
            .h(32.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .radius(k.radius.sm)
            .cursor(Cursor::Pointer)
            // The field keeps the keyboard: a press on a row must not take focus, or the panel
            // (which shows only while the field has it) would unmount under the press.
            .focusable(false)
            .on_press(move |s: &mut App, tx: &mut rune::Tx| {
                s.choose_pick_suggestion(at);
                // The press may have moved focus to the row; the next letter is the name's.
                tx.focus("pick-name", true);
            })
            .child(
                text(name)
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .truncate(),
            );
        // No row is filled until the keyboard moves: a plain Return still answers the dialog,
        // and Tab takes the first name without the panel suggesting Return would.
        if active {
            line = line.fill(k.c.hover).border(1.0, k.c.text_muted);
        }
        list = list.child(line);
    }
    let list = col()
        .key("pick-suggest-scroll")
        .w_full()
        .max_h(232.0)
        .scroll_edge_fade(8.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list);
    col()
        .w(440.0)
        .radius(10.0)
        .fill(if k.dark { k.c.bg_base } else { k.c.layer_02 })
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .child(list)
        .child(
            el().key("pick-suggest-rule")
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(
            row().px(10.0).py(6.0).child(
                text("Tab completes. Up and Down choose a name.")
                    .font(k.ty.caption())
                    .color(k.c.text_muted)
                    .truncate(),
            ),
        )
}
