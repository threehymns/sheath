use crate::app::App;
use rune::{El, TextEdit, TextStyle, Tx};
use rune_kit::{Kit, TextInput};
use std::collections::BTreeMap;

const NAME_TYPE: TextStyle = TextStyle::new(16.0, 500.0);
const NAME_PADDING: f32 = 8.0;

pub(super) fn rule_name_field(k: &Kit, fields: &BTreeMap<String, TextEdit>) -> El {
    rule_input(
        k,
        "name",
        TextInput::new(fields.get("name").expect("the editor seeds every field"))
            .placeholder("Rule name")
            // Accessibility-only: the field keeps its contents, so the placeholder
            // alone cannot name it once a rule is loaded.
            .label("Rule name")
            .width(None)
            .text_style(NAME_TYPE.lh(24.0))
            .plain(),
    )
    .ml(-NAME_PADDING)
}

pub(super) fn rule_field(
    k: &Kit,
    fields: &BTreeMap<String, TextEdit>,
    key: &str,
    label: &str,
    placeholder: &str,
    width: f32,
) -> El {
    rule_input(
        k,
        key,
        TextInput::new(fields.get(key).expect("the editor seeds every field"))
            .placeholder(placeholder)
            // Accessibility-only, as in `rule_name_field`: several fields share a row,
            // so each names its own purpose and which matcher it belongs to.
            .label(label)
            .width(Some(width)),
    )
}

fn rule_input(k: &Kit, key: &str, input: TextInput) -> El {
    let id = key.to_owned();
    let target = id.clone();
    input
        // The form scrolls and Tab can reach a field below the fold: bring its caret up
        // instead of leaving the focus ring off screen.
        .reveal_caret_on_focus(true)
        .on_edit(move |s: &mut App| {
            s.rule_fields_mut()
                .get_mut(&target)
                .expect("the editor seeds every field")
        })
        .on_change(|s: &mut App, tx: &mut Tx| {
            // A keystroke's commit lands its layout at once so the caret and glyphs never lag.
            // The keystroke that makes the draft dirty is also the one that first draws Save,
            // so ask for motion only when that answer changes: the actions row opens to fit it
            // (and closes again when the edit matches the file once more).
            let shown = s.rule_edit.as_ref().map(|edit| edit.shown_dirty);
            s.apply_rule_fields();
            if s.rule_edit.as_ref().map(|edit| edit.shown_dirty) != shown {
                tx.animated();
            }
        })
        .build(k)
        .key(format!("rule-field-{id}"))
}
