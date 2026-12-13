use actions::Setting;
use kdl::KdlDocument;

use crate::children::{remove_child, write_child};

/// The settings a document sets, with their values, and one problem per entry skipped:
/// an unknown name, or a known name whose value is not `#true`/`#false`. The values are
/// what the caller applies over its defaults; the problems name what it left alone.
pub fn read<S: Setting>(doc: Option<&KdlDocument>) -> (Vec<(S, bool)>, Vec<String>) {
    match doc {
        Some(doc) => parse(doc),
        None => (Vec::new(), Vec::new()),
    }
}

pub fn parse<S: Setting>(doc: &KdlDocument) -> (Vec<(S, bool)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for node in doc.nodes() {
        if node.name().value() != "settings" {
            continue;
        }
        for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
            let name = child.name().value();
            let Some(setting) = S::from_name(name) else {
                problems.push(format!("unknown setting `{name}`"));
                continue;
            };
            match child.get(0).and_then(|entry| entry.as_bool()) {
                Some(on) => out.push((setting, on)),
                None => problems.push(format!("`{name}` needs #true or #false")),
            }
        }
    }
    (out, problems)
}

pub fn write<S: Setting>(doc: &mut KdlDocument, setting: S, on: bool) {
    let body = format!("{} {}", setting.name(), if on { "#true" } else { "#false" });
    write_child(doc, "settings", setting.name(), &body);
}

pub fn remove<S: Setting>(doc: &mut KdlDocument, setting: S) {
    remove_child(doc, "settings", setting.name());
}
