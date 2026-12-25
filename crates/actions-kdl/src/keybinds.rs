use actions::{Action, Keybinds, Shortcut, default_shortcut};
use kdl::KdlDocument;

use crate::children::{remove_child, write_child};

/// A keybind table from a document, with the app's defaults under it.
pub fn read<A: Action>(doc: Option<&KdlDocument>) -> Keybinds<A> {
    match doc {
        Some(doc) => Keybinds::from_entries(parse(doc)),
        None => Keybinds::defaults(),
    }
}

/// The bindings a document names, in file order. An empty chord clears the shortcut.
pub fn parse<A: Action>(doc: &KdlDocument) -> Vec<(A, Option<Shortcut>)> {
    let mut out = Vec::new();
    for node in doc.nodes() {
        if node.name().value() != "keybinds" {
            continue;
        }
        for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
            let Some(action) = A::from_id(child.name().value()) else {
                continue;
            };
            let Some(raw) = child.get(0).and_then(|value| value.as_string()) else {
                continue;
            };
            let raw = raw.trim();
            let chord = if raw.is_empty() {
                None
            } else {
                match raw.parse::<Shortcut>() {
                    Ok(chord) => Some(chord),
                    Err(_) => continue,
                }
            };
            out.push((action, chord));
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Test {
        Rename,
        Copy,
    }

    impl Action for Test {
        const ALL: &'static [Self] = &[Test::Rename, Test::Copy];

        fn from_id(id: &str) -> Option<Test> {
            Test::ALL.iter().copied().find(|action| action.id() == id)
        }

        fn id(self) -> &'static str {
            match self {
                Test::Rename => "rename",
                Test::Copy => "copy",
            }
        }

        fn label(self) -> &'static str {
            self.id()
        }

        fn default_chord(self) -> Option<&'static str> {
            match self {
                Test::Rename => Some("f2"),
                Test::Copy => Some("ctrl+c"),
            }
        }
    }

    fn doc(text: &str) -> KdlDocument {
        text.parse().expect("the fixture parses")
    }

    #[test]
    fn malformed_entries_leave_the_default_alone() {
        let doc = doc("keybinds {\n    rename\n    copy 123\n}\n");
        let entries = parse::<Test>(&doc);
        assert!(
            entries.is_empty(),
            "malformed entries are skipped: {entries:?}"
        );
    }

    #[test]
    fn an_empty_chord_clears_the_shortcut() {
        let doc = doc("keybinds {\n    rename \"\"\n}\n");
        assert_eq!(parse::<Test>(&doc), vec![(Test::Rename, None)]);
    }

    #[test]
    fn a_quoted_chord_still_parses() {
        let doc = doc("keybinds {\n    rename \"f3\"\n}\n");
        assert_eq!(
            parse::<Test>(&doc),
            vec![(Test::Rename, Some("f3".parse().unwrap()))]
        );
    }
}
