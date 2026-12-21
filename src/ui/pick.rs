//! The picker's footer: New Folder, the filter dropdown, the name-or-path field with the
//! completion panel it floats, and the buttons that end the window. It sits on the window's own
//! background, a rule and nothing more above it.

mod suggest;

use crate::app::App;
use crate::app::pick::Mode;
use rune::{AutoComplete, Cursor, DragAutoScroll, El, HasPopup, ScrollSpec, col, el, row, text};
use rune_kit::headless::Popover;
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Placement, ScrollBar, ScrollBarStyle, Switch,
    TextInput, scrim,
};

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
            Button::new(label.clone())
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.toggle_pick_menu())
                .build(k)
                .key("pick-filter")
                .has_popup(HasPopup::Dialog)
                .label(format!("File type filter: {label}")),
        );
    }
    // Every mode has the field: a name to save under, a name or path to open and enter, or the
    // names a set of rows would answer with.
    let placeholder = match pick.mode {
        Mode::Save => "Name",
        Mode::Open => "Name or path",
        Mode::Folder => "Folder name or path",
    };
    left = left.child(
        Button::new("New Folder")
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .on_press(|s: &mut App, tx: &mut rune::Tx| s.new_folder(tx))
            .build(k)
            .key("pick-new-folder")
            .label("New Folder"),
    );
    // The field completes the name being typed. The panel floats over the rows above the footer,
    // anchored to the field, and takes no scrim: the field keeps the keyboard while it shows.
    let field = TextInput::new(&pick.name)
        .placeholder(placeholder)
        .on_edit(|s: &mut App| s.pick_name())
        // A paste is not a typed key, so it asks for the names that fit here; the text lands
        // after this handler, and the next poll completes from it.
        .on_input_paste(|s: &mut App, _, _| {
            s.begin_pick_suggestions();
            false
        })
        .on_submit(|s: &mut App, _: &mut rune::Tx| s.ask_accept())
        // The focused field sees Escape before the app does, and a picker has no layer under it
        // to close: the completion panel, the replace question and then the dialog take it.
        .on_key(|s: &mut App, event: &rune::KeyEvent, tx: &mut rune::Tx| {
            let plain = !event.mods.cmd && !event.mods.ctrl && !event.mods.alt;
            // A held Return is one press. The editor submits on every repeat, and the second
            // submit would answer the replace question the first one opened.
            if event.key == rune::Key::Enter && tx.key_repeat() {
                return true;
            }
            if event.key == rune::Key::Escape && plain {
                if s.close_pick_suggestions() {
                    return true;
                }
                if !s.dismiss_pick_confirmation() {
                    s.ask_cancel();
                }
                return true;
            }
            // The panel takes the arrows and Tab while it is up, before they reach the rows.
            if plain && s.pick_suggestion_key(event, tx) {
                return true;
            }
            // The field holds the keys, but Up and Down still walk the rows the picker is
            // choosing from, as the desktop pickers do; a single-line field has no use for them.
            if matches!(
                event.key,
                rune::Key::Up | rune::Key::Down | rune::Key::PageUp | rune::Key::PageDown
            ) && plain
            {
                return crate::app::list_key(s, event, tx);
            }
            // Typing asks for the names that fit; the panel appears while any do.
            if plain
                && !matches!(
                    event.key,
                    rune::Key::Escape
                        | rune::Key::Enter
                        | rune::Key::Tab
                        | rune::Key::Up
                        | rune::Key::Down
                        | rune::Key::PageUp
                        | rune::Key::PageDown
                )
            {
                s.begin_pick_suggestions();
            }
            false
        })
        // The highlighted row is the field's active descendant, so a screen reader follows the
        // arrow keys without the focus leaving the field.
        .active_descendant(
            pick.suggestion_highlight()
                .map(|at| format!("pick-suggest-{at}")),
        )
        .build(k)
        .key("pick-name")
        .label(placeholder)
        .has_popup(HasPopup::Listbox)
        .auto_complete(AutoComplete::List)
        .w_full();
    let field = if pick.suggestions_open() {
        // The listbox floats at the root, outside the field's subtree; say which element the
        // field completes into.
        field.controls("pick-suggest-content")
    } else {
        field
    };
    let anchor = Popover::new("pick-suggest")
        .trigger(el().key("pick-name-slot").grow(1.0).child(field))
        // Open first: `content_with` builds only while open, so the other order mounts an empty
        // surface that looks right in the state and never draws a row.
        .open(pick.suggestions_open())
        .content_with(|| suggest::panel(s, k))
        .placement(Placement::TopStart)
        .gap(6.0)
        .has_popup(Some(HasPopup::Listbox))
        .role("listbox")
        .modal(false)
        .focus_return(false)
        .label("Name suggestions")
        .build(layers);
    left = left.child(anchor.grow(1.0));
    // The answer itself, so the label and the disabled state cannot promise a choice it would
    // not print: a folder or a filtered-out row is focused but is not an answer.
    let answer = s.pick_answer();
    let chosen = answer.len();
    let replacing = s.pick_replacing_in(&answer);
    let accept = s.pick_accept_label(chosen, replacing.is_some());
    // An Open with a folder in front of it has no file to answer, but Accept still steps into
    // the folder, as Return does; only a mode with nothing to do keeps the button disabled.
    let enters = s.pick_would_enter();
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
                .disabled(chosen == 0 && !enters)
                .on_press(|s: &mut App| s.ask_accept())
                .build(k)
                .key("pick-accept"),
        );
    if pick.menu {
        menu_layer(s, k, layers);
    }
    if pick.choice_menu.is_some() {
        choice_menu_layer(s, k, layers);
    }
    let mut bar = col().key("pick-bar").w_full();
    if let Some(path) = replacing {
        bar = bar.child(confirm_line(k, path));
    }
    if !pick.choices.is_empty() {
        bar = bar.child(choices_line(s, k));
    }
    bar.child(divider(k)).child(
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

/// The controls a request's choices ask for: a switch for the protocol's boolean case, and a
/// button naming a combo's current value that opens the list of the others.
fn choices_line(s: &App, k: &Kit) -> El {
    let Some(pick) = &s.pick else {
        return row();
    };
    // A request may ask for more controls than the footer's width holds. The line stays one
    // side-by-side row, and scrolls sideways when they do not fit, so every control is still
    // reachable rather than squeezed to nothing or pushed off the edge.
    let mut line = row()
        .key("pick-choices")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(16.0)
        .center_y()
        .scroll_x();
    for (index, choice) in pick.choices.iter().enumerate() {
        if choice.choice.values.is_empty() {
            line = line.child(
                Switch::new(choice.at == 1)
                    .label(&choice.choice.label)
                    .on_toggle(move |s: &mut App| s.toggle_pick_choice(index))
                    .build(k)
                    .key(format!("pick-choice-{index}")),
            );
        } else {
            let current = choice
                .choice
                .values
                .get(choice.at)
                .map(|(_, label)| label.clone())
                .unwrap_or_default();
            let label = format!("{}: {current}", choice.choice.label);
            line = line.child(
                Button::new(label.clone())
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut App| s.toggle_pick_choice_menu(index))
                    .build(k)
                    .key(format!("pick-choice-{index}"))
                    .has_popup(HasPopup::Dialog)
                    .label(label),
            );
        }
    }
    line
}

/// The one question a Save asks before it answers: the file the path already names.
fn confirm_line(k: &Kit, path: &std::path::Path) -> El {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    row().key("pick-confirm").w_full().px(12.0).py(10.0).child(
        text(format!("“{name}” already exists. Replace it?"))
            .font(k.ty.ui)
            .color(k.c.text_base)
            .truncate(),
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
            index == pick.menu_at,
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
        pick.menu_at == pick.filters.len(),
    ));
    // A request can carry a long list of types, and the sheet must not grow past the window:
    // it scrolls, with a row of clearance around the highlight the keyboard walks.
    let list = col()
        .key("pick-menu-scroll")
        .w_full()
        .max_h(320.0)
        .scroll_edge_fade(10.0)
        .scroll_margin(36.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list)
        // The bar follows the system show preference, pitched at the rows' stride
        // (36pt rows, 1pt apart); a list that fits shows none.
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).row_pitch(37.0));
    let panel = col()
        .key("pick-menu")
        .role("dialog")
        .label("File type filters")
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

/// The values of the open combo, over a scrim: the same sheet the filter dropdown uses, since
/// the picker has only the one list of choices to show.
fn choice_menu_layer(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(pick) = &s.pick else {
        return;
    };
    let Some(index) = pick.choice_menu else {
        return;
    };
    let Some(choice) = pick.choices.get(index) else {
        return;
    };
    let mut list = col()
        .key("pick-choice-menu-list")
        .w_full()
        .gap(1.0)
        .px(6.0)
        .py(6.0);
    for (at, (_, label)) in choice.choice.values.iter().enumerate() {
        let active = at == choice.at;
        let focused = at == pick.choice_at;
        let mut name = label.clone();
        if active {
            name.push_str(", selected");
        }
        let mut line = row()
            .key(format!("pick-choice-{index}-{at}"))
            .role("button")
            .label(name)
            .w_full()
            .h(36.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(k.radius.sm)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut App| s.choose_pick_choice_value(index, at))
            .child(
                text(label.clone())
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .truncate(),
            );
        if focused {
            line = line.fill(k.c.hover).border(1.0, k.c.text_muted);
        } else if active {
            line = line.fill(k.c.hover);
        }
        list = list.child(line);
    }
    let list = col()
        .key("pick-choice-scroll")
        .w_full()
        .max_h(320.0)
        .scroll_edge_fade(10.0)
        .scroll_margin(36.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list)
        // As the filter sheet's: the bar follows the system show preference, pitched at the
        // rows' stride (36pt rows, 1pt apart).
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).row_pitch(37.0));
    let panel = col()
        .key("pick-choice-menu")
        .role("dialog")
        .label(choice.choice.label.clone())
        .w(420.0)
        .radius(10.0)
        .fill(if k.dark { k.c.bg_base } else { k.c.layer_02 })
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .modal(true, |s: &mut App| s.close_pick_choice_menu())
        .child(
            row().px(12.0).py(8.0).child(
                text(choice.choice.label.clone())
                    .font(k.ty.ui_medium)
                    .color(k.c.text_muted),
            ),
        )
        .child(
            el().key("pick-choice-menu-rule")
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(list);
    layers.push(
        scrim("pick-choice-scrim", |s: &mut App| {
            s.close_pick_choice_menu()
        })
        .fill(k.alpha(k.c.black, 0.28)),
    );
    layers.push(
        col()
            .key("pick-choice-menu-slot")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_center()
            .child(panel),
    );
}

/// One line of the filter sheet: the filter's name, its globs faint beside it, and the fill that
/// says which filter is on.
fn filter_line(k: &Kit, index: usize, label: &str, globs: &str, active: bool, focused: bool) -> El {
    let mut name = if globs.is_empty() {
        label.to_owned()
    } else {
        format!("{label}: {globs}")
    };
    if active {
        name.push_str(", selected");
    }
    let mut line = row()
        .key(format!("pick-filter-{index}"))
        .role("button")
        .label(name)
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
    if focused {
        line = line.fill(k.c.hover).border(1.0, k.c.text_muted);
    } else if active {
        line = line.fill(k.c.hover);
    }
    line
}
