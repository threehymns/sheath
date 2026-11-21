//! The picker's footer: the filter dropdown, the name-or-path field, and the buttons that end
//! the window. It sits on the window's own background, a rule and nothing more above it.

use crate::app::App;
use crate::app::pick::Mode;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextInput, scrim};

use super::divider;

pub(super) fn bar(s: &App, k: &Kit, layers: &mut Vec<El>) -> El {
    let Some(pick) = &s.pick else {
        return col();
    };
    // The left group takes whatever the buttons leave, so the name field is as wide as the
    // footer allows instead of a fixed measure with a gap beside it.
    let mut left = row().gap(8.0).center_y().grow(1.0);
    if !pick.filters.is_empty() {
        let label = pick
            .filter()
            .map(|filter| filter.label.clone())
            .unwrap_or_else(|| "All files".to_owned());
        left = left.child(
            Button::new(label)
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.toggle_pick_menu())
                .build(k)
                .key("pick-filter"),
        );
    }
    // Every mode has the field: a name to save under, or a name or path to open and enter. A set
    // of rows has no name, so the field says what the set holds instead.
    let placeholder = match s.pick_set() {
        Some((files, folders)) => set_label(files, folders),
        None => match pick.mode {
            Mode::Save => "Name".to_owned(),
            Mode::Open => "Name or path".to_owned(),
            Mode::Folder => "Folder name or path".to_owned(),
        },
    };
    left = left.child(
        el().key("pick-name-slot").grow(1.0).child(
            TextInput::new(&pick.name)
                .placeholder(placeholder.as_str())
                .on_edit(|s: &mut App| s.pick_name())
                .on_submit(|s: &mut App, _: &mut rune::Tx| s.ask_accept())
                .build(k)
                .key("pick-name")
                .w_full(),
        ),
    );
    // The answer itself, so the label and the disabled state cannot promise a choice it would
    // not print: a folder or a filtered-out row is focused but is not an answer.
    let chosen = s.pick_answer().len();
    let accept = match (pick.mode, chosen) {
        (Mode::Open, many) if pick.multiple && many > 1 => format!("Open {many} Items"),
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
                .disabled(chosen == 0)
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
            .child(left)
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
        let line = filter_line(
            k,
            index,
            &filter.label,
            &filter.globs.join(", "),
            index == pick.filter,
        );
        list = list.child(line);
    }
    // The catch-all finishes the list, so whichever filter is on can be turned off again from
    // the row that names none: its index is past the filters, where `filter()` answers nothing.
    list = list.child(filter_line(
        k,
        pick.filters.len(),
        "All files",
        "",
        pick.filter().is_none(),
    ));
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

/// What a set of rows says in the field that has no name for it: how many of each kind the
/// answer holds. The accept button counts the files alone, so a folder named here is one Enter
/// steps into rather than one the choice returns.
fn set_label(files: usize, folders: usize) -> String {
    let part = |count: usize, noun: &str| match count {
        1 => format!("1 {noun}"),
        _ => format!("{count} {noun}s"),
    };
    let mut parts = Vec::new();
    if files > 0 {
        parts.push(part(files, "file"));
    }
    if folders > 0 {
        parts.push(part(folders, "folder"));
    }
    format!("{} selected", parts.join(" and "))
}

/// One line of the filter sheet: the filter's name, its globs faint beside it, and the fill that
/// says which filter is on.
fn filter_line(k: &Kit, index: usize, label: &str, globs: &str, active: bool) -> El {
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
            text(label.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        );
    if !globs.is_empty() {
        line = line.child(
            text(globs.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_muted)
                .truncate(),
        );
    }
    if active {
        line = line.fill(k.c.hover);
    }
    line
}
