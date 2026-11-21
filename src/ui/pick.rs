//! The picker's footer: the filter dropdown, the Save field, and the buttons that end the
//! window.

use crate::app::App;
use crate::app::pick::Mode;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextInput, scrim};

use super::divider;

pub(super) fn bar(s: &App, k: &Kit, layers: &mut Vec<El>) -> El {
    let Some(pick) = &s.pick else {
        return col();
    };
    let mut left = row().gap(8.0).center_y();
    if !pick.filters.is_empty() {
        let label = pick
            .filter()
            .map(|filter| filter.label.clone())
            .unwrap_or_else(|| "All Files".to_owned());
        left = left.child(
            Button::new(label)
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.toggle_pick_menu())
                .build(k)
                .key("pick-filter"),
        );
    }
    if pick.mode == Mode::Save {
        left = left.child(
            TextInput::new(&pick.name)
                .placeholder("Name")
                .width(Some(280.0))
                .on_edit(|s: &mut App| s.pick_name())
                .on_submit(|s: &mut App, _: &mut rune::Tx| s.ask_accept())
                .build(k)
                .key("pick-name"),
        );
    }
    let chosen = s.selection_len();
    let accept = match (pick.mode, pick.multiple, chosen) {
        (Mode::Open, true, many) if many > 1 => format!("Open {many} Items"),
        _ => pick.mode.accept_label().to_owned(),
    };
    let right = row()
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.ask_cancel())
                .build(k)
                .key("pick-cancel"),
        )
        .child(
            Button::new(accept)
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .disabled(pick.mode == Mode::Open && s.selected_entry().is_none())
                .on_press(|s: &mut App| s.ask_accept())
                .build(k)
                .key("pick-accept"),
        );
    if pick.menu {
        menu_layer(s, k, layers);
    }
    col().key("pick-bar").w_full().child(divider(k)).child(
        row()
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(12.0)
            .center_y()
            .fill(k.c.layer_02)
            .child(left)
            .child(el().grow(1.0))
            .child(right),
    )
}

/// The filter list, over a scrim: the footer's dropdown opens upward as a sheet rather than a
/// floating menu, because it is the picker's only list besides the files.
fn menu_layer(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(pick) = &s.pick else {
        return;
    };
    let mut list = col()
        .key("pick-menu-list")
        .w_full()
        .gap(1.0)
        .px(6.0)
        .py(6.0);
    for (index, filter) in pick.filters.iter().enumerate() {
        let active = index == pick.filter;
        let mut line = row()
            .key(format!("pick-filter-{index}"))
            .w_full()
            .h(36.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(k.radius.sm)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut App| s.choose_pick_filter(index))
            .child(
                text(filter.label.clone())
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .truncate(),
            )
            .child(
                text(filter.globs.join(", "))
                    .font(k.ty.caption())
                    .color(k.c.text_muted)
                    .truncate(),
            );
        if active {
            line = line.fill(k.c.hover);
        }
        list = list.child(line);
    }
    let panel = col()
        .key("pick-menu")
        .w(420.0)
        .radius(10.0)
        .fill(if k.dark { k.c.bg_base } else { k.c.layer_02 })
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .modal(true, |s: &mut App| s.close_pick_menu())
        .child(
            row()
                .px(12.0)
                .py(8.0)
                .child(text("Show").font(k.ty.ui_medium).color(k.c.text_muted)),
        )
        .child(
            el().key("pick-menu-rule")
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(list);
    layers.push(
        scrim("pick-menu-scrim", |s: &mut App| s.close_pick_menu()).fill(k.alpha(k.c.black, 0.28)),
    );
    layers.push(
        col()
            .key("pick-menu-slot")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_center()
            .child(panel),
    );
}
