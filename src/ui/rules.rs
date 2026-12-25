use crate::app::{App, RULE_ROW_HEIGHT, RuleDrag, new_rule_row_key, rule_row_key};
use crate::config;
use crate::icons;
use crate::rules::{Kind, RuleDisplay};
use rune::{Anim, Drag, El, GrowthSpec, Key, Phase, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use rune_theme_opencode as theme;
use std::borrow::Cow;
use std::rc::Rc;

use super::dialogs::error_text;
use super::rule_editor::rule_editor;
use super::settings::{SETTINGS_CARD_WIDTH, SETTINGS_ROW_INSET, settings_section_action};

// Hairline between rows plus the padding above and below them: one step of a drag.
const RULE_ROW_GAP: f32 = 1.0 + 2.0 * ROW_PAD;

// Card kept around a row's hover fill, so the fill clears the hairline and the card edge.
const ROW_MARGIN: f32 = 4.0;

// Padding inside a row, and half the gap a drag opens between rows.
const ROW_PAD: f32 = 4.0;

const READ_ONLY_PICKER: &str = "Editing rules is unavailable while the file picker is open.";
const READ_ONLY_BROKEN: &str = "The rules stay read only until the file parses again.";

// The rule text line is fixed height; the separator above a later row adds one point. An editor
// or an empty note starts from an estimate and is replaced by its measured height once mounted.
const RULE_ROW_SPAN: f32 = RULE_ROW_HEIGHT + 2.0 * ROW_PAD;
const RULE_SEPARATOR_SPAN: f32 = 1.0;
const EMPTY_NOTE_SPAN: f32 = 44.0;
const EDITOR_SPAN: f32 = 360.0;

// Short sections keep the original static rows so editor animations and drags behave exactly as
// before; long sections virtualize, where the per-frame cost of building every row is the win.
const VIRTUAL_RULE_ROWS: usize = 40;

pub(super) fn rules_settings(s: &App, k: &'static Kit) -> El {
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
    let entries = Rc::new(s.rules.display_rows());
    page = page.child(rule_section(s, k, Kind::Folder, read_only, entries.clone()));
    page.child(rule_section(s, k, Kind::Entry, read_only, entries))
}

struct SectionPlan {
    kind: Kind,
    members: Vec<usize>,
    add_index: Option<usize>,
    empty: bool,
    read_only: bool,
}

#[derive(Clone, Copy)]
enum RuleSlot {
    Empty,
    Rule { index: usize, slot: usize },
    Adding(usize),
}

impl SectionPlan {
    fn count(&self) -> usize {
        self.members.len() + usize::from(self.empty) + usize::from(self.add_index.is_some())
    }

    fn slot_at(&self, i: usize) -> Option<RuleSlot> {
        let start = usize::from(self.empty);
        if self.empty && i == 0 {
            return Some(RuleSlot::Empty);
        }
        if i >= start && i - start < self.members.len() {
            let slot = i - start;
            return Some(RuleSlot::Rule {
                index: self.members[slot],
                slot,
            });
        }
        if i == start + self.members.len() {
            return self.add_index.map(RuleSlot::Adding);
        }
        None
    }

    fn has_separator(&self, slot: RuleSlot) -> bool {
        match slot {
            RuleSlot::Empty => false,
            RuleSlot::Rule { slot, .. } => slot > 0,
            RuleSlot::Adding(_) => !self.members.is_empty(),
        }
    }

    fn height(&self, s: &App, i: usize) -> Option<f32> {
        let slot = self.slot_at(i)?;
        let separator = f32::from(self.has_separator(slot)) * RULE_SEPARATOR_SPAN;
        let base = match slot {
            RuleSlot::Empty => EMPTY_NOTE_SPAN,
            RuleSlot::Rule { index, .. } => {
                let editing = !self.read_only
                    && s.rule_edit
                        .as_ref()
                        .is_some_and(|edit| !edit.new && edit.index == index);
                if editing { EDITOR_SPAN } else { RULE_ROW_SPAN }
            }
            RuleSlot::Adding(index) => {
                let editing = !self.read_only
                    && s.rule_edit.as_ref().is_some_and(|edit| {
                        edit.new && edit.index == index && edit.draft.kind == self.kind
                    });
                if editing { EDITOR_SPAN } else { 24.0 }
            }
        };
        Some(base + separator)
    }
}

fn rule_section(
    s: &App,
    k: &'static Kit,
    kind: Kind,
    read_only: bool,
    entries: Rc<Vec<RuleDisplay>>,
) -> El {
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
    let row_count = members.len()
        + usize::from(adding.is_some())
        + usize::from(members.is_empty() && adding.is_none());
    if s.rule_edit.is_some() || row_count <= VIRTUAL_RULE_ROWS {
        let mut rows = Vec::new();
        if members.is_empty() && adding.is_none() {
            rows.push(empty_note(k, empty));
        }
        for (slot, &index) in members.iter().enumerate() {
            let Some(info) = entries.get(index) else {
                continue;
            };
            let editing = if read_only {
                None
            } else {
                s.rule_edit
                    .as_ref()
                    .filter(|edit| !edit.new && edit.index == index)
            };
            let row = match editing {
                Some(edit) => rule_editor(k, edit),
                None => rule_row(s, k, index, slot, kind, read_only, info),
            };
            rows.push(col().w_full().child(row));
        }
        if let Some(edit) = adding {
            rows.push(col().w_full().child(rule_editor(k, edit)));
        }
        return settings_section_action(
            k,
            section_key,
            title,
            add_rule_button(k, kind, read_only),
            rows,
            s.rule_drag.dragging().is_none(),
        );
    }
    let plan = Rc::new(SectionPlan {
        kind,
        empty: members.is_empty() && adding.is_none(),
        members,
        add_index: adding.map(|edit| edit.index),
        read_only,
    });
    let heights_version = (
        read_only,
        plan.empty,
        plan.members.len(),
        plan.add_index,
        entries.len(),
        s.rule_edit.as_ref().map(|edit| {
            (
                edit.new,
                edit.index,
                matches!(edit.draft.kind, Kind::Folder),
            )
        }),
    );
    let build_plan = plan.clone();
    let build_entries = entries.clone();
    let build = move |s: &App, i: usize| {
        let Some(slot) = build_plan.slot_at(i) else {
            return row();
        };
        let mut wrapped = col().w_full();
        if build_plan.has_separator(slot) {
            wrapped = wrapped.child(rule_separator(k));
        }
        let content = match slot {
            RuleSlot::Empty => empty_note(k, empty),
            RuleSlot::Rule { index, slot } => {
                let Some(info) = build_entries.get(index) else {
                    return row();
                };
                let editing = if build_plan.read_only {
                    None
                } else {
                    s.rule_edit
                        .as_ref()
                        .filter(|edit| !edit.new && edit.index == index)
                };
                match editing {
                    Some(edit) => rule_editor(k, edit),
                    None => rule_row(
                        s,
                        k,
                        index,
                        slot,
                        build_plan.kind,
                        build_plan.read_only,
                        info,
                    ),
                }
            }
            RuleSlot::Adding(index) => s
                .rule_edit
                .as_ref()
                .filter(|edit| {
                    !build_plan.read_only
                        && edit.new
                        && edit.index == index
                        && edit.draft.kind == build_plan.kind
                })
                .map(|edit| rule_editor(k, edit))
                .unwrap_or_else(row),
        };
        wrapped.child(content)
    };
    let height_plan = plan.clone();
    let rows = col()
        .key(format!("{section_key}-rows"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            plan.count(),
            RULE_ROW_SPAN,
            {
                let key_plan = plan.clone();
                move |_s: &App, i: usize| match key_plan.slot_at(i) {
                    Some(RuleSlot::Empty) => Cow::Owned(match key_plan.kind {
                        Kind::Folder => "settings-folder-rules-empty".to_owned(),
                        Kind::Entry => "settings-entry-rules-empty".to_owned(),
                    }),
                    Some(RuleSlot::Rule { index, .. }) => Cow::Owned(rule_row_key(index)),
                    Some(RuleSlot::Adding(index)) => Cow::Owned(new_rule_row_key(index)),
                    None => Cow::Owned("rule-row-missing".to_owned()),
                }
            },
            build,
        )
        .virtual_row_heights(move |s: &App, i| height_plan.height(s, i))
        .virtual_row_heights_version(heights_version);
    let mut body = col().w_full();
    if s.rule_drag.dragging().is_none() {
        body = body.clip_rounded(k.radius.lg);
    }
    let body = body.child(rows);
    let mut label = row().w_full().min_h(20.0).gap(8.0).center_y().child(
        text(title)
            .key(format!("{section_key}-label"))
            .font(k.ty.ui_medium.lh(16.0))
            .color(k.c.text_muted)
            .mx(SETTINGS_ROW_INSET)
            .grow(1.0)
            .truncate(),
    );
    if let Some(action) = add_rule_button(k, kind, read_only) {
        label = label.child(action.mr(SETTINGS_ROW_INSET));
    }
    let card = k.elevate(
        col()
            .key(format!("{section_key}-card"))
            .w_full()
            .radius(k.radius.lg)
            .fill(k.c.bg_base)
            .child(body),
        &k.elevation.raised,
    );
    col()
        .key(section_key)
        .w_full()
        .gap(8.0)
        .child(label)
        .child(card)
}

fn rule_separator(k: &Kit) -> El {
    row()
        .w_full()
        .px(SETTINGS_ROW_INSET)
        .child(el().h(1.0).grow(1.0).fill(k.c.border_muted))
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
    info: &RuleDisplay,
) -> El {
    if s.rules.rules.get(index).is_none() {
        return row();
    }
    let deleting = !read_only && s.rule_delete_ask == Some(index);
    let shift = s.rule_drag.shift(kind, slot);
    let dragging = s.rule_drag.dragging() == Some((kind, slot));
    let key = &info.key;
    let summary = &info.summary;
    let details = &info.details;
    let mut line = row()
        .key(key)
        .role("listitem")
        .label(summary.to_owned())
        .w(SETTINGS_CARD_WIDTH - 2.0 * ROW_MARGIN)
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
                    text(summary.to_owned())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(
                    text(details.to_owned())
                        .font(k.ty.caption())
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        );
    if deleting {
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
                    .label(format!("Delete {summary}"))
                    .on_press(move |s: &mut App| s.ask_delete_rule(index))
                    .build(k)
                    .key(format!("delete-rule-{index}"))
                    .group_opacity(0.0, 1.0),
            );
    }
    line = line.offset(0.0, shift);
    if dragging {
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
