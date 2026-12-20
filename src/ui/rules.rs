use crate::app::{App, RULE_ROW_HEIGHT, RuleDrag, rule_key};
use crate::config;
use crate::icons;
use crate::rules::Kind;
use crate::settings_search::SettingsTarget;
use rune::{Anim, Drag, El, Key, Phase, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use rune_theme_opencode as theme;

use super::dialogs::error_text;
use super::rule_editor::rule_editor;
use super::settings::{SETTINGS_ROW_INSET, settings_section_action};

// Hairline between rows plus the padding above and below them: one step of a drag.
const RULE_ROW_GAP: f32 = 1.0 + 2.0 * ROW_PAD;

// Card kept around a row's hover fill, so the fill clears the hairline and the card edge.
const ROW_MARGIN: f32 = 4.0;

// Padding inside a row, and half the gap a drag opens between rows.
const ROW_PAD: f32 = 4.0;

const READ_ONLY_PICKER: &str = "Editing rules is unavailable while the file picker is open.";
const READ_ONLY_BROKEN: &str = "The rules stay read only until the file parses again.";

pub(super) fn rules_settings(s: &App, k: &Kit, card_width: f32) -> El {
    let mut page = col().key("settings-rules").w_full().gap(24.0);
    // A picker changes nothing in the config file, so its rules are shown but not edited.
    let picking = s.pick.is_some();
    let read_only = s.rules_read_only();
    if let Some(error) = s
        .store
        .error(config::CONFIG)
        .or(s.store.write_error.as_deref())
        .or(s.rule_error.as_deref())
    {
        let mut banner = col()
            .key("rules-error")
            .w_full()
            .gap(8.0)
            .child(error_text(k, error));
        if read_only {
            let why = if picking {
                READ_ONLY_PICKER
            } else {
                READ_ONLY_BROKEN
            };
            banner = banner.child(read_only_note(k, why));
        }
        page = page.child(
            banner.child(
                row().gap(8.0).child(
                    Button::new("Open in Editor")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| s.open_config_in_editor())
                        .build(k)
                        .key("open-config-editor"),
                ),
            ),
        );
    } else if picking {
        page = page.child(read_only_note(k, READ_ONLY_PICKER));
    }
    if let Some(message) = &s.rule_query {
        page = page.child(
            text(message.clone())
                .key("rules-no-match")
                .font(k.ty.caption())
                .color(k.c.text_muted)
                .mx(SETTINGS_ROW_INSET)
                .wrap(),
        );
    }
    page = page.child(rule_section(s, k, Kind::Folder, read_only, card_width));
    page.child(rule_section(s, k, Kind::Entry, read_only, card_width))
}

fn rule_section(s: &App, k: &Kit, kind: Kind, read_only: bool, card_width: f32) -> El {
    let (section_key, title, empty) = match kind {
        Kind::Folder => (
            "settings-folder-rules",
            "Folder rules",
            "No folder rules yet. Add Rule starts one for the folder on screen, or write a \
             folder-rule in config.kdl.",
        ),
        Kind::Entry => (
            "settings-entry-rules",
            "Entry rules",
            "No entry rules yet. Add Rule starts one for the selected entry, or write an \
             entry-rule in config.kdl.",
        ),
    };
    let members = section_indices(s, kind);
    let adding = if read_only {
        None
    } else {
        s.rule_edit
            .as_ref()
            .filter(|edit| edit.new && edit.draft.kind == kind)
    };
    let mut rows = Vec::new();
    if members.is_empty() && adding.is_none() {
        rows.push(empty_note(k, empty));
    }
    for (slot, &index) in members.iter().enumerate() {
        let editing = if read_only {
            None
        } else {
            s.rule_edit
                .as_ref()
                .filter(|edit| !edit.new && edit.index == index)
        };
        let row = match editing {
            Some(edit) => rule_editor(k, edit, card_width),
            None => rule_row(s, k, index, slot, kind, read_only, card_width),
        };
        let mut cell = col().w_full().child(row);
        if editing.is_some()
            && let Some(strength) = s.settings_search.pulse(SettingsTarget::Rule(index))
        {
            cell = cell
                .radius(k.radius.lg)
                .fill(k.c.bg_base.mix(k.c.border_focus, 0.08 * strength))
                .border(1.0, k.alpha(k.c.border_focus, 0.65 * strength));
        }
        rows.push(cell);
    }
    if let Some(edit) = adding {
        rows.push(col().w_full().child(rule_editor(k, edit, card_width)));
    }
    let target = match kind {
        Kind::Folder => SettingsTarget::FolderRules,
        Kind::Entry => SettingsTarget::EntryRules,
    };
    let highlight = s.settings_search.pulse(target).map(|strength| {
        (
            k.c.bg_base.mix(k.c.border_focus, 0.08 * strength),
            k.alpha(k.c.border_focus, 0.65 * strength),
        )
    });
    let section = settings_section_action(
        k,
        section_key,
        title,
        add_rule_button(k, kind, read_only),
        rows,
        s.rule_drag.dragging().is_none(),
        highlight,
    )
    .role("group")
    .label(title)
    .focusable(true)
    .tab_index(-1);
    // While the landing pulse marks the card, a ring around the label and card as well
    // would double the outline; once the pulse is gone the ring is the focus cue.
    if s.settings_search.flashing(target) {
        section.no_focus_ring()
    } else {
        section
            .radius(k.radius.lg)
            .focus_ring(2.0, 2.0, k.c.border_focus)
            .focus_ring_radius(k.radius.lg + 2.0)
    }
}

fn add_rule_button(k: &Kit, kind: Kind, read_only: bool) -> Option<El> {
    if read_only {
        return None;
    }
    let key = match kind {
        Kind::Folder => "add-folder-rule",
        Kind::Entry => "add-entry-rule",
    };
    Some(
        Button::new("Add Rule")
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| s.open_new_rule(kind))
            .build(k)
            .key(key),
    )
}

fn section_indices(s: &App, kind: Kind) -> Vec<usize> {
    s.rules
        .rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.kind == kind)
        .map(|(index, _)| index)
        .collect()
}

fn read_only_note(k: &Kit, message: &str) -> El {
    text(message)
        .key("rules-read-only")
        .font(k.ty.caption())
        .color(k.c.text_muted)
        .mx(SETTINGS_ROW_INSET)
        .wrap()
}

fn empty_note(k: &Kit, message: &str) -> El {
    row().w_full().px(SETTINGS_ROW_INSET).py(10.0).child(
        text(message)
            .font(k.ty.caption())
            .color(k.c.text_muted)
            .wrap(),
    )
}

fn rule_row(
    s: &App,
    k: &Kit,
    index: usize,
    slot: usize,
    kind: Kind,
    read_only: bool,
    card_width: f32,
) -> El {
    let Some(rule) = s.rules.rules.get(index) else {
        return row();
    };
    let key = rule_key(&s.rules.rules, index).unwrap_or_default();
    let mut line = row()
        .key(key)
        .role("listitem")
        .label(rule.summary())
        .w((card_width - 2.0 * ROW_MARGIN).max(0.0))
        .mx(ROW_MARGIN)
        .my(ROW_PAD)
        .min_h(RULE_ROW_HEIGHT)
        .px(SETTINGS_ROW_INSET - ROW_MARGIN)
        .py(5.0)
        .gap(12.0)
        .center_y()
        .radius(k.radius.lg - ROW_MARGIN)
        .hover(k.c.hover)
        .hover_group()
        .child(icon(&icons::GRIP, 14.0).color(k.c.icon_faint))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(rule.summary())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(
                    text(rule.details())
                        .font(k.ty.caption())
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        );
    if let Some(strength) = s.settings_search.pulse(SettingsTarget::Rule(index)) {
        line = line
            .fill(k.c.bg_base.mix(k.c.border_focus, 0.10 * strength))
            .border(1.0, k.alpha(k.c.border_focus, 0.65 * strength));
    }
    if !read_only && s.rule_delete_ask == Some(index) {
        line = line
            .child(
                text("Delete this rule?")
                    .font(k.ty.caption())
                    .color(k.c.text_muted),
            )
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut App| s.cancel_delete_rule())
                    .build(k)
                    .key(format!("cancel-delete-rule-{index}")),
            )
            .child(
                Button::new("Delete")
                    .variant(ButtonVariant::Danger)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| s.delete_rule(index))
                    .build(k)
                    .key(format!("confirm-delete-rule-{index}")),
            );
    } else if !read_only {
        line = line
            .on_drag(
                move |s: &mut App, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                    Phase::Down => {
                        s.rule_dragged = false;
                        s.rule_drag.press(s.settings_scroll_offset());
                    }
                    Phase::Move => {
                        // The page may have scrolled under the pointer since the press: count
                        // that displacement so the row preview and drop slot stay in step.
                        let travel = s.rule_drag.travel(drag.dy, s.settings_scroll_offset());
                        if s.rule_edit.is_some() {
                            if s.rule_edit.as_ref().is_some_and(|edit| edit.dirty())
                                || !RuleDrag::travelled(drag.dy)
                            {
                                if RuleDrag::travelled(drag.dy) {
                                    s.rule_dragged = true;
                                }
                                return;
                            }
                            s.close_rule_edit();
                        }
                        tx.animated();
                        let count = s
                            .rules
                            .rules
                            .iter()
                            .filter(|rule| rule.kind == kind)
                            .count();
                        s.rule_drag.follow(
                            kind,
                            slot,
                            count,
                            drag.dy,
                            travel,
                            drag.h + RULE_ROW_GAP,
                        );
                        if s.rule_drag.moves() {
                            s.rule_dragged = true;
                        }
                    }
                    Phase::Up => {
                        if s.rule_drag.dragging().is_some() {
                            let travel = s.rule_drag.travel(drag.dy, s.settings_scroll_offset());
                            let count = s
                                .rules
                                .rules
                                .iter()
                                .filter(|rule| rule.kind == kind)
                                .count();
                            s.rule_drag.follow(
                                kind,
                                slot,
                                count,
                                drag.dy,
                                travel,
                                drag.h + RULE_ROW_GAP,
                            );
                        }
                        if let Some((from, to)) = s.rule_drag.end(drag.cancelled()) {
                            let members = section_indices(s, kind);
                            if let (Some(&from), Some(&to)) = (members.get(from), members.get(to)) {
                                tx.instant();
                                s.move_rule(from, to);
                            }
                        }
                    }
                },
            )
            .focusable(true)
            // The rules card clips its rows, so a ring outside the row would lose its
            // sides and bottom; draw it inside the row.
            .focus_ring(2.0, -2.0, k.c.border_focus)
            .press_on_return()
            .on_key(move |s: &mut App, event, _| {
                if !event.mods.alt || s.rule_edit_dirty() {
                    return false;
                }
                let members = section_indices(s, kind);
                let target = match event.key {
                    Key::Up if slot > 0 => slot - 1,
                    Key::Down if slot + 1 < members.len() => slot + 1,
                    _ => return false,
                };
                if let (Some(&from), Some(&to)) = (members.get(slot), members.get(target)) {
                    s.move_rule(from, to);
                }
                true
            })
            .on_press(move |s: &mut App| {
                if !s.rule_dragged {
                    s.toggle_rule_edit(index);
                }
            })
            .child(
                IconButton::new(&theme::icons::TRASH)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label(format!("Delete {}", rule.summary()))
                    .on_press(move |s: &mut App| s.ask_delete_rule(index))
                    .build(k)
                    .key(format!("delete-rule-{index}"))
                    .group_opacity(0.0, 1.0),
            );
    } else if read_only {
        // A search jump still lands on a read-only row: it can take programmatic focus and
        // draw the focus ring, but stays out of the Tab order and offers no press or drag.
        line = line
            .focusable(true)
            .tab_index(-1)
            .focus_ring(2.0, -2.0, k.c.border_focus);
    }
    line = line.offset(0.0, s.rule_drag.shift(kind, slot));
    if s.rule_drag.dragging() == Some((kind, slot)) {
        line = k.elevate(
            line.raise()
                .offset_motion(Anim::INSTANT)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_focus),
            &k.elevation.raised,
        );
    }
    line
}
