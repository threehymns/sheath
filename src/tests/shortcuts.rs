use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Tx};
use std::fs;

/// The label the field under `key` is drawn with, read from the accessible tree.
fn drawn_label(tree: &rune::accesskit::TreeUpdate, key: &str) -> Option<String> {
    tree.nodes.iter().find_map(|(_, node)| {
        (node.author_id() == Some(key))
            .then(|| node.label().map(str::to_owned))
            .flatten()
    })
}

#[test]
fn the_default_shortcuts_run_their_commands() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    let rename = event_for(&app, Action::Rename, Key::Function(2));
    assert!(crate::app::on_key(&mut app, &rename, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
    app.close_sheet();

    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let refresh = event_for(&app, Action::Refresh, Key::Command('r'));
    assert!(crate::app::on_key(&mut app, &refresh, &mut tx));
    app.settle_scan();
    assert!(names(&app).contains(&"late.txt"));

    let settings = event_for(&app, Action::OpenSettings, Key::Command(','));
    assert!(crate::app::on_key(&mut app, &settings, &mut tx));
    assert_eq!(app.settings, Some(SettingsTab::General));
}

#[test]
fn the_search_shortcut_focuses_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    let slash = event_for(&app, Action::FocusSearch, Key::Text("/".to_owned()));
    assert!(crate::app::on_key(&mut app, &slash, &mut tx));
    assert!(app.search.focused, "the search field takes the keyboard");
    assert!(app.search.text.is_empty(), "the slash is not typed into it");
}

#[test]
fn a_recorded_shortcut_replaces_the_default() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    let f5: rune::Shortcut = "f5".parse().unwrap();
    app.set_binding(Action::Rename, Some(&f5)).unwrap();
    assert!(path.exists(), "the change is saved as it's made");

    let old = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    assert!(!crate::app::on_key(&mut app, &old, &mut tx));
    assert!(app.sheet.is_none());

    let new = KeyEvent {
        key: Key::Function(5),
        mods: Mods::default(),
    };
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
}

#[test]
fn a_taken_shortcut_moves_to_the_command_being_edited() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let rename = app.keybinds.chord(Action::Rename).cloned().unwrap();

    app.set_binding(Action::Rename, Some(&refresh))
        .expect("a taken shortcut moves instead of failing");
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Some(&rename),
        "the command that held the new keys takes the old ones"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("rename \"ctrl+r\""),
        "the edited row is written: {text}"
    );
    assert!(
        text.contains("refresh \"f2\""),
        "and so is the row it took the keys from: {text}"
    );

    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let old = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    app.settle_scan();
    assert!(
        names(&app).contains(&"late.txt"),
        "F2 runs Refresh now, so the new file appears"
    );
    assert!(app.sheet.is_none(), "F2 no longer renames");

    let new = KeyEvent {
        key: Key::Command('r'),
        mods: refresh.modifiers(),
    };
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
}

#[test]
fn a_command_that_lost_its_shortcut_keeps_an_empty_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let copy = app.keybinds.chord(Action::Copy).cloned().unwrap();
    assert_eq!(app.keybinds.chord(Action::InvertSelection), None);

    app.set_binding(Action::InvertSelection, Some(&copy))
        .expect("the shortcut moves");
    assert_eq!(app.keybinds.chord(Action::InvertSelection), Some(&copy));
    assert_eq!(
        app.keybinds.chord(Action::Copy),
        None,
        "Copy had no chord to give back"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("invert-selection \"ctrl+c\""), "{text}");
    assert!(
        text.contains("copy \"\""),
        "a command that lost its shortcut keeps an empty chord: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::InvertSelection), Some(&copy));
    assert_eq!(saved.chord(Action::Copy), None);
}

#[test]
fn a_swap_back_to_the_defaults_leaves_no_lines_in_the_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let rename = app.keybinds.chord(Action::Rename).cloned().unwrap();

    app.set_binding(Action::Rename, Some(&refresh)).unwrap();
    app.set_binding(Action::Rename, Some(&rename)).unwrap();

    let defaults = Keybinds::defaults();
    assert_eq!(
        app.keybinds.chord(Action::Rename),
        defaults.chord(Action::Rename)
    );
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        defaults.chord(Action::Refresh)
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "the default needs no line: {text}"
    );
    assert!(
        !text.contains("refresh"),
        "the default needs no line: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), defaults.chord(Action::Rename));
    assert_eq!(
        saved.chord(Action::Refresh),
        defaults.chord(Action::Refresh)
    );
}

#[test]
fn the_field_takes_a_taken_shortcut_without_an_error() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    click(&mut rt, "record-rename-field");

    for pressed in [true, false] {
        rt.physical_input(PhysicalInput::Key {
            key: PhysicalKeyCode::BracketLeft,
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        });
        rt.frame(0.1);
    }

    assert!(
        rt.state.recorders[&Action::Rename].error().is_none(),
        "a taken shortcut is moved, not refused"
    );
    assert!(!rt.state.recorders[&Action::Rename].is_recording());

    let f2: rune::Shortcut = "f2".parse().unwrap();
    let back_chord = Keybinds::defaults().chord(Action::Back).cloned().unwrap();
    assert_eq!(
        rt.state.keybinds.chord(Action::Rename),
        Some(&back_chord),
        "the keys Back had are the keys Rename recorded"
    );
    assert_eq!(rt.state.keybinds.chord(Action::Back), Some(&f2));

    let rename = rt.state.keybinds.keycaps(Action::Rename).join(" ");
    let back = rt.state.keybinds.keycaps(Action::Back).join(" ");
    assert_ne!(rename, back, "the two rows do not show the same keys");
    let tree = rt.accessibility_tree();
    assert_eq!(
        drawn_label(&tree, "record-rename-field"),
        Some(rename),
        "the edited row shows the keys it took"
    );
    assert_eq!(
        drawn_label(&tree, "record-back-field"),
        Some(back),
        "the row it moved from shows the keys it was given"
    );
}

#[test]
fn keybinds_round_trip_through_their_own_kdl_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f5: rune::Shortcut = "f5".parse().unwrap();
    app.set_binding(Action::Rename, Some(&f5)).unwrap();
    app.set_binding(Action::Move, None).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("keybinds {"), "the file is KDL: {text}");
    assert!(
        text.contains("rename \"f5\""),
        "the chord is written: {text}"
    );
    assert!(
        text.contains("move \"\""),
        "a cleared shortcut stays cleared: {text}"
    );

    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&f5));
    assert_eq!(saved.chord(Action::Move), None);
    assert_eq!(
        saved.chord(Action::Refresh),
        Keybinds::defaults().chord(Action::Refresh)
    );
}

#[test]
fn a_broken_keybinds_file_keeps_the_defaults_and_says_so() {
    let dir = fixture();
    let path = dir.path().join("keybinds.kdl");
    fs::write(&path, "keybinds { rename \"f5\"").unwrap();

    let store = crate::config::Store::at(dir.path().to_path_buf());
    let problem = store
        .problem(crate::config::KEYBINDS)
        .expect("the file does not parse");
    assert!(
        problem.detail.starts_with("line "),
        "the error names the place: {}",
        problem.detail
    );
    assert!(
        problem.report.contains(&path.display().to_string()),
        "and the report names the file: {}",
        problem.report
    );
    let binds = actions_kdl::keybinds::read(store.doc(crate::config::KEYBINDS));
    assert_eq!(
        binds.chord(Action::Rename),
        Keybinds::defaults().chord(Action::Rename)
    );
}
