use crate::app::App;
use rune::{Cursor, DragAutoScroll, El, GrowthSpec, ScrollSpec, Spring, col, el, row, text};
use rune_kit::{Kit, scrim};
use std::borrow::Cow;

pub(super) fn rule_picker_layer(s: &App, k: &'static Kit, layers: &mut Vec<El>) {
    let Some(_selected) = s.rule_picker else {
        return;
    };
    let panel = if k.dark { k.c.bg_base } else { k.c.layer_02 };
    let mut list = col().key("rule-picker-list").w_full().px(6.0).py(6.0);
    if s.rules.rules.is_empty() {
        list = list.child(
            row()
                .key("rule-picker-none")
                .px(12.0)
                .py(14.0)
                .child(text("No rules yet").font(k.ty.ui).color(k.c.text_faint)),
        );
    } else {
        list = list
            .motion(Spring::NONE)
            .instant_changes()
            .hover_motion_within(Spring::NONE, Spring::NONE)
            .growth(GrowthSpec {
                spring: Spring::NONE,
                ..GrowthSpec::default()
            })
            .virtual_rows(
                s.rules.rules.len(),
                41.0,
                |_: &App, index| Cow::Owned(format!("rule-picker-{index}")),
                move |s: &App, index| rule_picker_row(s, k, index),
            );
    }
    let panel = col()
        .key("rule-picker")
        .role("dialog")
        .label("Rules")
        .w(520.0)
        .max_h(440.0)
        .radius(10.0)
        .fill(panel)
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .modal(true, |s: &mut App| s.close_rule_picker())
        .child(
            row()
                .px(10.0)
                .py(8.0)
                .child(text("Rules").font(k.ty.ui_medium).color(k.c.text_muted)),
        )
        .child(
            el().key("rule-picker-rule")
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(
            col()
                .key("rule-picker-scroll")
                .w_full()
                .max_h(380.0)
                .scroll_edge_fade(12.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
                .child(list),
        );
    layers.push(
        scrim("rule-picker-scrim", |s: &mut App| s.close_rule_picker())
            .fill(k.alpha(k.c.black, 0.28)),
    );
    layers.push(
        col()
            .key("rule-picker-slot")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .pt(72.0)
            .child(row().w_full().justify_center().child(panel)),
    );
}

fn rule_picker_row(s: &App, k: &'static Kit, index: usize) -> El {
    let Some(rule) = s.rules.rules.get(index) else {
        return row();
    };
    let active = s.rule_picker == Some(index);
    // The name the row reads by, as the pick sheet's filter rows are labelled: the visible
    // name and details together, with ", selected" on the highlighted rule.
    let details = rule.details();
    let mut name = match &rule.name {
        Some(name) => format!("{name}: {details}"),
        None => details.clone(),
    };
    if active {
        name.push_str(", selected");
    }
    let mut labels = col().grow(1.0).min_w(0.0).gap(1.0);
    if let Some(name) = &rule.name {
        labels = labels.child(
            text(name.clone())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .truncate(),
        );
    }
    labels = labels.child(
        text(details)
            .font(k.ty.caption())
            .color(k.c.text_muted)
            .truncate(),
    );
    let mut line = row()
        .role("button")
        .label(name)
        .w_full()
        .h(40.0)
        .mb(1.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| s.choose_rule(index))
        .child(labels)
        .child(
            text(rule.kind_label())
                .font(k.ty.caption())
                .color(k.c.text_muted),
        );
    if active {
        line = line.fill(k.c.hover);
    }
    line
}
