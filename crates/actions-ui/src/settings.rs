use rune::{Color, El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

pub const ROW_HEIGHT: f32 = 48.0;

pub const ROW_INSET: f32 = 16.0;

pub fn settings_section(k: &Kit, key: &str, title: &str, rows: Vec<El>) -> El {
    settings_section_action(k, key, title, None, rows, true, None)
}

/// A titled card of rows. `highlight` overrides the card's fill and border while a search
/// result has just landed on the section.
pub fn settings_section_action(
    k: &Kit,
    key: &str,
    title: &str,
    action: Option<El>,
    rows: Vec<El>,
    clip: bool,
    highlight: Option<(Color, Color)>,
) -> El {
    let mut body = col().key(format!("{key}-rows")).w_full();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            body = body.child(settings_rule(k));
        }
        body = body.child(row);
    }
    let body = if clip {
        body.clip_rounded(k.radius.lg)
    } else {
        body
    };
    let mut card_body = col()
        .key(format!("{key}-card"))
        .w_full()
        .radius(k.radius.lg)
        .fill(k.c.bg_base)
        .child(body);
    if let Some((fill, border)) = highlight {
        card_body = card_body.fill(fill).border(1.0, border);
    }
    let card = k.elevate(card_body, &k.elevation.raised);
    let mut label = row().w_full().min_h(20.0).gap(8.0).center_y().child(
        text(title)
            .key(format!("{key}-label"))
            .font(k.ty.ui_medium.lh(16.0))
            .color(k.c.text_muted)
            .mx(ROW_INSET)
            .grow(1.0)
            .truncate(),
    );
    if let Some(action) = action {
        label = label.child(action.mr(ROW_INSET));
    }
    col().key(key).w_full().gap(8.0).child(label).child(card)
}

fn settings_rule(k: &Kit) -> El {
    row()
        .w_full()
        .px(ROW_INSET)
        .child(el().h(1.0).grow(1.0).fill(k.c.border_muted))
}

pub fn settings_row(
    k: &Kit,
    glyph: &'static Icon,
    label: &str,
    description: Option<&str>,
    control: El,
) -> El {
    let mut labels = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(label).font(k.ty.ui).color(k.c.text_base).truncate());
    if let Some(description) = description {
        labels = labels.child(
            text(description.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_muted)
                .wrap(),
        );
    }
    row()
        .w_full()
        .min_h(ROW_HEIGHT)
        .px(ROW_INSET)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(icon(glyph, 16.0).color(k.c.icon_muted))
        .child(labels)
        .child(control)
}
