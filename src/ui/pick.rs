//! The picker's footer: New Folder, the filter dropdown, the name-or-path field with the
//! completion panel it floats, and the buttons that end the window. It sits on the window's own
//! background, a rule and nothing more above it.

mod suggest;

use crate::app::App;
use crate::app::pick::{Mode, Pick};
use rune::{AutoComplete, Cursor, DragAutoScroll, El, HasPopup, ScrollSpec, col, el, row, text};
use rune_kit::headless::Popover;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Placement, Switch, TextInput, scrim};

use super::divider;

pub(super) fn bar(s: &App, k: &Kit, layers: &mut Vec<El>) -> El {
    let pick = s
        .pick
        .as_ref()
        .expect("the picker bar is drawn only for a picker");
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
            .key("pick-new-folder"),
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
        .content_with(|| suggest::panel(pick, k))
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
    let chosen = s.pick_answer_len();
    let replacing = s.pick_replacing();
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
        menu_layer(pick, k, layers);
    }
    if let Some(index) = pick.choice_menu {
        choice_menu_layer(pick, index, k, layers);
    }
    let mut bar = col().key("pick-bar").w_full();
    if let Some(path) = replacing {
        bar = bar.child(confirm_line(k, path));
    }
    if !pick.choices.is_empty() {
        bar = bar.child(choices_line(pick, k));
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
fn choices_line(pick: &Pick, k: &Kit) -> El {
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
                Button::new(label)
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut App| s.toggle_pick_choice_menu(index))
                    .build(k)
                    .key(format!("pick-choice-{index}"))
                    .has_popup(HasPopup::Dialog),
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
fn menu_layer(pick: &Pick, k: &Kit, layers: &mut Vec<El>) {
    let mut rows = Vec::with_capacity(pick.filters.len() + 1);
    for (index, filter) in pick.filters.iter().enumerate() {
        rows.push(filter_line(
            k,
            index,
            &filter.label,
            &filter.globs.join(", "),
            index == pick.filter,
            index == pick.menu_at,
        ));
    }
    // The catch-all finishes the list, so whichever filter is on can be turned off again from
    // the row that names none: its index is past the filters, where `filter()` answers nothing.
    rows.push(filter_line(
        k,
        pick.filters.len(),
        "All files",
        "",
        pick.filter().is_none(),
        pick.menu_at == pick.filters.len(),
    ));
    modal_sheet(
        k,
        layers,
        SheetKeys {
            panel: "pick-menu",
            scroll: "pick-menu-scroll",
            scrim: "pick-menu-scrim",
        },
        "Show",
        "File type filters",
        |s: &mut App| s.close_pick_menu(),
        rows,
    );
}

/// The values of the open combo, over a scrim: the same sheet the filter dropdown uses, since
/// the picker has only the one list of choices to show.
fn choice_menu_layer(pick: &Pick, index: usize, k: &Kit, layers: &mut Vec<El>) {
    // The open index comes from picker state, so a stale index draws no sheet instead of
    // panicking on a choice list that no longer has that entry.
    let Some(choice) = pick.choices.get(index) else {
        return;
    };
    let rows = choice
        .choice
        .values
        .iter()
        .enumerate()
        .map(|(at, (_, label))| {
            sheet_row(
                k,
                format!("pick-choice-{index}-{at}"),
                label,
                None,
                at == choice.at,
                at == pick.choice_at,
                move |s: &mut App| s.choose_pick_choice_value(index, at),
            )
        })
        .collect();
    modal_sheet(
        k,
        layers,
        SheetKeys {
            panel: "pick-choice-menu",
            scroll: "pick-choice-scroll",
            scrim: "pick-choice-scrim",
        },
        &choice.choice.label,
        &choice.choice.label,
        |s: &mut App| s.close_pick_choice_menu(),
        rows,
    );
}

/// The element keys of one picker sheet: the panel and its parts, plus the scrolling wrapper
/// and the scrim, which the choice sheet keys without its `-menu` half.
struct SheetKeys<'a> {
    panel: &'a str,
    scroll: &'a str,
    scrim: &'a str,
}

/// One sheet over the picker: a scrim, a centred panel with a heading row and a scrolling list
/// of `rows`.
fn modal_sheet(
    k: &Kit,
    layers: &mut Vec<El>,
    keys: SheetKeys,
    heading: &str,
    label: &str,
    close: fn(&mut App),
    rows: Vec<El>,
) {
    let mut list = col()
        .key(format!("{}-list", keys.panel))
        .w_full()
        .gap(1.0)
        .px(6.0)
        .py(6.0);
    for row in rows {
        list = list.child(row);
    }
    // A request can carry a long list of rows, and the sheet must not grow past the window:
    // it scrolls, with a row of clearance around the highlight the keyboard walks.
    let list = col()
        .key(keys.scroll)
        .w_full()
        .max_h(320.0)
        .scroll_edge_fade(10.0)
        .scroll_margin(36.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list);
    let panel = col()
        .key(keys.panel)
        .role("dialog")
        .label(label)
        .w(420.0)
        .radius(10.0)
        .fill(if k.dark { k.c.bg_base } else { k.c.layer_02 })
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .modal(true, close)
        .child(
            row()
                .px(12.0)
                .py(8.0)
                .child(text(heading).font(k.ty.ui_medium).color(k.c.text_muted)),
        )
        .child(
            el().key(format!("{}-rule", keys.panel))
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(list);
    layers.push(scrim(keys.scrim, close).fill(k.alpha(k.c.black, 0.28)));
    layers.push(
        col()
            .key(format!("{}-slot", keys.panel))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_center()
            .child(panel),
    );
}

/// One line of a picker sheet: the label, an optional faint detail beside it, and the fill that
/// says which row is on or focused.
fn sheet_row(
    k: &Kit,
    key: String,
    label: &str,
    detail: Option<&str>,
    active: bool,
    focused: bool,
    on_press: impl Fn(&mut App) + 'static,
) -> El {
    let mut name = match detail {
        Some(detail) => format!("{label}: {detail}"),
        None => label.to_owned(),
    };
    if active {
        name.push_str(", selected");
    }
    let mut line = row()
        .key(key)
        .role("button")
        .label(name)
        .w_full()
        .h(36.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .child(
            text(label.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        );
    if let Some(detail) = detail {
        line = line.child(
            text(detail.to_owned())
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

/// One line of the filter sheet: the filter's name, its globs faint beside it, and the fill that
/// says which filter is on.
fn filter_line(k: &Kit, index: usize, label: &str, globs: &str, active: bool, focused: bool) -> El {
    sheet_row(
        k,
        format!("pick-filter-{index}"),
        label,
        (!globs.is_empty()).then_some(globs),
        active,
        focused,
        move |s: &mut App| s.choose_pick_filter(index),
    )
}
