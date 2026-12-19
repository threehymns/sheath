//! The codec's contract: read blocks, write one key, leave the rest of the document alone.

use actions::{Action, Keybinds, Setting};
use kdl::KdlDocument;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Flag {
    Grid,
}

impl Setting for Flag {
    fn from_name(name: &str) -> Option<Flag> {
        (name == "grid").then_some(Flag::Grid)
    }

    fn name(self) -> &'static str {
        "grid"
    }
}

fn document() -> KdlDocument {
    r#"
// keep this comment
keybinds {
    rename "f3"
    copy ""
}

other {
    keep 1
}
"#
    .parse()
    .expect("the fixture parses")
}

#[test]
fn a_document_reads_over_the_defaults() {
    let doc = document();
    let binds = actions_kdl::keybinds::read::<Test>(Some(&doc));
    assert_eq!(binds.accelerator(Test::Rename), "f3");
    assert_eq!(binds.chord(Test::Copy), None, "an empty chord clears it");
}

#[test]
fn a_missing_document_is_the_defaults() {
    let binds = actions_kdl::keybinds::read::<Test>(None);
    assert_eq!(binds.accelerator(Test::Rename), "f2");
}

#[test]
fn unknown_actions_and_broken_chords_leave_the_default_alone() {
    let doc: KdlDocument = "keybinds {\n    missing \"f4\"\n    rename \"f3x\"\n}"
        .parse()
        .expect("the fixture parses");
    let binds = actions_kdl::keybinds::read::<Test>(Some(&doc));
    assert_eq!(binds.accelerator(Test::Rename), "f2");
}

#[test]
fn writing_one_chord_keeps_comments_and_other_nodes() {
    let mut doc = document();
    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(
            Test::Copy,
            Some(&"ctrl+x".parse().expect("the chord parses")),
        )
        .expect("Ctrl+X is free");
    actions_kdl::keybinds::set(&mut doc, &binds, Test::Copy);

    let text = doc.to_string();
    assert!(text.contains("copy \"ctrl+x\""), "the new chord is written");
    assert!(text.contains("// keep this comment"), "comments survive");
    assert!(text.contains("keep 1"), "unrelated nodes survive");
}

#[test]
fn a_default_chord_is_removed_instead_of_written_down() {
    let mut doc = document();
    let binds = Keybinds::<Test>::defaults();
    actions_kdl::keybinds::set(&mut doc, &binds, Test::Rename);

    let text = doc.to_string();
    assert!(!text.contains("rename"), "the override is taken out");
    assert!(text.contains("// keep this comment"));
}

#[test]
fn clearing_writes_an_empty_chord() {
    let mut doc = document();
    let mut binds = Keybinds::<Test>::defaults();
    binds.set(Test::Rename, None).expect("clearing succeeds");
    actions_kdl::keybinds::set(&mut doc, &binds, Test::Rename);
    assert!(doc.to_string().contains("rename \"\""));
}

#[test]
fn a_setting_parses_writes_and_removes_in_place() {
    let doc: KdlDocument = "settings {\n    grid #true\n}"
        .parse()
        .expect("the fixture parses");
    assert_eq!(
        actions_kdl::settings::parse::<Flag>(&doc),
        vec![(Flag::Grid, true)]
    );

    let mut doc: KdlDocument = "// keep\nsettings {\n    grid #true\n}\n"
        .parse()
        .expect("the fixture parses");
    actions_kdl::settings::write(&mut doc, Flag::Grid, false);
    assert!(doc.to_string().contains("grid #false"));
    assert!(doc.to_string().contains("// keep"));

    actions_kdl::settings::remove(&mut doc, Flag::Grid);
    assert!(!doc.to_string().contains("grid"));
    assert!(doc.to_string().contains("// keep"));
}

#[test]
fn removing_a_string_setting_clears_it_from_every_settings_block() {
    let mut doc: KdlDocument = "settings {\n    grid #true\n    window-material \"acrylic\"\n}\nsettings {\n    inspector #false\n    window-material \"mica\"\n}\n"
        .parse()
        .expect("the fixture parses");
    assert_eq!(
        actions_kdl::settings::read_string(&doc, "window-material"),
        Some("acrylic".to_owned()),
        "the first block's value is the one read"
    );

    actions_kdl::settings::remove_string(&mut doc, "window-material");

    assert_eq!(
        actions_kdl::settings::read_string(&doc, "window-material"),
        None,
        "no later block brings the value back"
    );
    let text = doc.to_string();
    assert!(!text.contains("window-material"), "{text}");
    assert!(
        text.contains("grid #true"),
        "the first block's unrelated setting stays: {text}"
    );
    assert!(
        text.contains("inspector #false"),
        "the second block's unrelated setting stays: {text}"
    );
}

#[test]
fn a_string_setting_escapes_special_characters_so_any_value_round_trips() {
    let mut doc: KdlDocument = "settings {\n    grid #true\n}\n"
        .parse()
        .expect("the fixture parses");
    let value =
        "a \"quoted\" \\ path\nnext\u{0001}\u{007F}\u{0085}\u{200E}\u{2028}\u{2029}\u{FEFF}";

    actions_kdl::settings::write_string(&mut doc, "window-material", value);

    let text = doc.to_string();
    let reparsed: KdlDocument = text.parse().expect("the written file parses");
    assert_eq!(
        actions_kdl::settings::read_string(&reparsed, "window-material").as_deref(),
        Some(value),
        "the value survives the write: {text}"
    );
    assert!(text.contains("grid #true"), "{text}");
}
