//! The session file's `appearance` node: the desktop appearance the last run saw, kept so
//! the next launch can hand it to Rune before the first window exists. Rune's portal worker
//! otherwise makes that first frame wait out its first answer (up to 100 ms) on D-Bus
//! reads; seeded, the first frame draws at once and a differing answer redraws it once.

use kdl::{KdlDocument, KdlEntry, KdlNode};
use rune::Appearance;
use std::path::Path;

/// The node a saved appearance renders as: `dark` only when the desktop said either way,
/// `reduced-motion` always, so an absent property reads back as no preference.
pub(super) fn node(appearance: Appearance) -> KdlNode {
    let mut node = KdlNode::new("appearance");
    if let Some(dark) = appearance.dark {
        node.push(KdlEntry::new_prop("dark", dark));
    }
    node.push(KdlEntry::new_prop(
        "reduced-motion",
        appearance.reduced_motion,
    ));
    node
}

/// The appearance a document names, from its first `appearance` node whose properties are
/// typed as they should be: a node with a wrongly typed property is passed over for a valid
/// duplicate below it, as the other session values are. An absent `dark` is `None` (the
/// desktop says neither), an absent `reduced-motion` is no reduced motion, and a node with
/// neither property names nothing.
pub(super) fn appearance_in_doc(doc: &KdlDocument) -> Option<Appearance> {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "appearance")
        .find_map(|node| {
            let dark = node.get("dark");
            let reduced_motion = node.get("reduced-motion");
            if dark.is_none() && reduced_motion.is_none() {
                return None;
            }
            if dark.is_some_and(|entry| entry.as_bool().is_none())
                || reduced_motion.is_some_and(|entry| entry.as_bool().is_none())
            {
                return None;
            }
            Some(Appearance {
                dark: dark.and_then(|entry| entry.as_bool()),
                reduced_motion: reduced_motion
                    .and_then(|entry| entry.as_bool())
                    .unwrap_or(false),
            })
        })
}

/// The appearance a session file's text names, or `None` when it names none or does not
/// parse: the seed a damaged file cannot give is no worse than the wait it replaces, and
/// loading the session proper still reports the damage.
#[cfg(test)]
fn appearance_in(text: &str) -> Option<Appearance> {
    let doc: KdlDocument = text.parse().ok()?;
    appearance_in_doc(&doc)
}

/// Reads one session file for the appearance it names alone, so a launch can seed Rune
/// before the window exists without loading the whole session: one small file read and one
/// node's properties, against the portal answer the seed stands in for.
#[cfg(test)]
pub(crate) fn appearance_seed_at(path: &Path) -> Option<Appearance> {
    appearance_in(&crate::vfs::read_to_string(path).ok()?)
}

#[cfg(test)]
mod tests {
    use super::super::{Session, FILE};
    use super::{appearance_in, appearance_seed_at};
    use rune::Appearance;

    #[test]
    fn the_appearance_survives_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());
        assert_eq!(
            session.appearance, None,
            "a missing file remembers no appearance"
        );

        session.appearance = Some(Appearance {
            dark: Some(true),
            reduced_motion: false,
        });
        session.remember(dir.path());

        let loaded = Session::at(path);
        assert_eq!(
            loaded.appearance,
            Some(Appearance {
                dark: Some(true),
                reduced_motion: false,
            })
        );
        assert_eq!(loaded.folder(), Some(dir.path()));
    }

    #[test]
    fn the_seed_reads_only_the_appearance_a_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(appearance_seed_at(&path), None, "a missing file seeds nothing");

        let seed_from = |text: &str| {
            std::fs::write(&path, text).unwrap();
            appearance_seed_at(&path)
        };
        assert_eq!(
            seed_from("appearance dark=#true\n"),
            Some(Appearance {
                dark: Some(true),
                reduced_motion: false,
            }),
            "an absent reduced-motion is no reduced motion"
        );
        assert_eq!(
            seed_from("appearance reduced-motion=#true\n"),
            Some(Appearance {
                dark: None,
                reduced_motion: true,
            }),
            "an absent dark is the desktop saying neither"
        );
        assert_eq!(
            seed_from(
                "appearance dark=\"yes\" reduced-motion=#true\n\
                 appearance dark=#false reduced-motion=#false\n"
            ),
            Some(Appearance {
                dark: Some(false),
                reduced_motion: false,
            }),
            "a wrongly typed duplicate is passed over for the valid one"
        );
        assert_eq!(seed_from("folder \"/tmp\"\n"), None, "no node, no seed");
        assert_eq!(appearance_in("appearance {"), None, "a damaged file seeds nothing");
    }
}
