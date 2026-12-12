use super::helpers::*;
use crate::app::{App, SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Shortcut, ShortcutError, Tx};
use std::fs;

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

/// Records a chord the way the settings field does: out of the recorder, into the app.
fn record(app: &mut App, action: Action, key: PhysicalKeyCode, mods: Mods) {
    app.recorders
        .get_mut(&action)
        .expect("every action has a recorder")
        .begin();
    let input = PhysicalInput::Key {
        key,
        mods,
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: mods,
    };
    assert!(app.record_key(action, &input), "the field takes the key");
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
fn a_taken_shortcut_moves_to_the_command_that_records_it() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let f2: Shortcut = "f2".parse().unwrap();

    record(&mut app, Action::Rename, PhysicalKeyCode::KeyR, ctrl());

    let recorder = app.recorders.get(&Action::Rename).unwrap();
    assert!(recorder.error().is_none(), "the field shows no error");
    assert!(!recorder.is_recording(), "the field keeps the keys");
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Some(&f2),
        "Refresh takes the chord Rename had"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("rename \"ctrl+r\"") && text.contains("refresh \"f2\""),
        "both changes are in the file: {text}"
    );

    let taken = event_for(&app, Action::Rename, Key::Command('r'));
    assert!(crate::app::on_key(&mut app, &taken, &mut tx));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "the new keys run the edited command"
    );
    app.close_sheet();

    fs::write(dir.path().join("later.txt"), "later").unwrap();
    let old = event_for(&app, Action::Refresh, Key::Function(2));
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    app.settle_scan();
    assert!(
        names(&app).contains(&"later.txt"),
        "the old keys run Refresh now, not Rename"
    );
}

#[test]
fn a_command_without_a_shortcut_takes_the_keys_and_leaves_the_other_unbound() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();

    record(
        &mut app,
        Action::InvertSelection,
        PhysicalKeyCode::KeyR,
        ctrl(),
    );

    assert_eq!(app.keybinds.chord(Action::InvertSelection), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), None);
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("invert-selection \"ctrl+r\"") && text.contains("refresh \"\""),
        "the moved chord and the cleared one are in the file: {text}"
    );
    assert_eq!(saved_keybinds(&dir).chord(Action::Refresh), None);
}

#[test]
fn swapping_back_leaves_both_defaults_out_of_the_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);

    record(&mut app, Action::Rename, PhysicalKeyCode::KeyR, ctrl());
    record(&mut app, Action::Refresh, PhysicalKeyCode::KeyR, ctrl());

    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Keybinds::defaults().chord(Action::Rename),
        "Rename is back on F2, the chord Refresh traded away"
    );
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Keybinds::defaults().chord(Action::Refresh)
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename") && !text.contains("refresh"),
        "a command on its default has no line: {text}"
    );
}

#[test]
fn a_chord_another_command_uses_is_refused() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    assert_eq!(
        app.set_binding(Action::Back, Some(&refresh)),
        Err(ShortcutError::Conflict)
    );
    assert_eq!(app.keybinds.chord(Action::Back), Some(&back));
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
