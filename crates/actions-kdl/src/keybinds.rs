use actions::{Action, Keybinds, Shortcut, default_shortcut};
use kdl::KdlDocument;

use crate::children::{remove_child, write_child};

/// A keybind table from a document, with the app's defaults under it, and one problem
/// per entry skipped: an unknown command, a known command with no quoted chord, or a
/// chord that does not parse. The table applies over the defaults; the problems name
/// what it left alone.
pub fn read<A: Action>(doc: Option<&KdlDocument>) -> (Keybinds<A>, Vec<String>) {
    match doc {
        Some(doc) => {
            let (entries, problems) = parse(doc);
            (Keybinds::from_entries(entries), problems)
        }
        None => (Keybinds::defaults(), Vec::new()),
    }
}

/// The bindings a document names, in file order, with one problem per skipped entry.
/// An explicitly empty chord (`""`) clears the shortcut; an entry with no quoted chord
/// at all is a problem and is skipped instead, so the default stands — only the empty
/// string a user wrote can clear a binding, never a missing or mistyped value.
pub fn parse<A: Action>(doc: &KdlDocument) -> (Vec<(A, Option<Shortcut>)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for node in doc.nodes() {
        if node.name().value() != "keybinds" {
            continue;
        }
        for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
            let id = child.name().value();
            let Some(action) = A::from_id(id) else {
                problems.push(format!("unknown command `{id}`"));
                continue;
            };
            let Some(value) = child.get(0).and_then(|value| value.as_string()) else {
                problems.push(format!("`{id}` needs a quoted chord"));
                continue;
            };
            let raw = value.trim();
            let chord = if raw.is_empty() {
                None
            } else {
                match raw.parse::<Shortcut>() {
                    Ok(chord) => Some(chord),
                    Err(_) => {
                        problems.push(format!("`{id}` chord `{raw}` does not parse"));
                        continue;
                    }
                }
            };
            out.push((action, chord));
        }
    }
    (out, problems)
}

/// Writes one action's chord, or takes its line out when it is the default again.
pub fn set<A: Action>(doc: &mut KdlDocument, keybinds: &Keybinds<A>, action: A) {
    let current = keybinds.chord(action);
    if current == default_shortcut(action).as_ref() {
        remove_child(doc, "keybinds", action.id());
        return;
    }
    let text = match current {
        Some(chord) => format!("{} \"{chord}\"", action.id()),
        None => format!("{} \"\"", action.id()),
    };
    write_child(doc, "keybinds", action.id(), &text);
}
