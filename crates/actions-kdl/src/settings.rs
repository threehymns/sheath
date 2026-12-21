use actions::Setting;
use kdl::KdlDocument;

use crate::children::{remove_child, write_child};

/// The settings a document sets, with their values.
pub fn read<S: Setting>(doc: Option<&KdlDocument>) -> Vec<(S, bool)> {
    doc.map(parse).unwrap_or_default()
}

pub fn parse<S: Setting>(doc: &KdlDocument) -> Vec<(S, bool)> {
    let mut out = Vec::new();
    for node in doc.nodes() {
        if node.name().value() != "settings" {
            continue;
        }
        for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
            let Some(setting) = S::from_name(child.name().value()) else {
                continue;
            };
            if let Some(on) = child.get(0).and_then(|entry| entry.as_bool()) {
                out.push((setting, on));
            }
        }
    }
    out
}

pub fn write<S: Setting>(doc: &mut KdlDocument, setting: S, on: bool) {
    let body = format!("{} {}", setting.name(), if on { "#true" } else { "#false" });
    write_child(doc, "settings", setting.name(), &body);
}

pub fn remove<S: Setting>(doc: &mut KdlDocument, setting: S) {
    remove_child(doc, "settings", setting.name());
}

/// The value of a setting that names a choice rather than flipping a switch, such as
/// `window-material "mica"`. The host decides what the names mean.
pub fn read_string(doc: &KdlDocument, name: &str) -> Option<String> {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "settings")
        .filter_map(|node| node.children())
        .flat_map(|kids| kids.nodes())
        .find(|child| child.name().value() == name)
        .and_then(|child| child.get(0))
        .and_then(|entry| entry.as_string())
        .map(str::to_owned)
}

/// Writes a string setting, quoted and escaped as KDL so any value round-trips.
pub fn write_string(doc: &mut KdlDocument, name: &str, value: &str) {
    let body = format!("{name} {}", quoted(value));
    write_child(doc, "settings", name, &body);
}

fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' | '"' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            // Control, line-break, bidi and BOM characters KDL refuses to read literally take a
            // unicode escape.
            '\u{0000}'..='\u{001F}'
            | '\u{007F}'
            | '\u{0085}'
            | '\u{200E}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}' => out.push_str(&format!("\\u{{{:X}}}", ch as u32)),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub fn remove_string(doc: &mut KdlDocument, name: &str) {
    remove_child(doc, "settings", name);
}
