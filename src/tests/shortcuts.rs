use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Shortcut, Tx};
use std::fs;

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
fn a_chord_another_command_uses_moves_to_the_edited_command() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    app.set_binding(Action::Back, Some(&refresh)).unwrap();

    assert_eq!(app.keybinds.chord(Action::Back), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Some(&back),
        "the other command takes the chord the edited command had"
    );
    assert!(
        app.recorders
            .values()
            .all(|recorder| recorder.error().is_none()),
        "no field shows an error"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("back "),
        "the edited command is saved: {text}"
    );
    assert!(
        text.contains("refresh "),
        "the other command is saved: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Back), Some(&refresh));
    assert_eq!(saved.chord(Action::Refresh), Some(&back));
}

#[test]
fn the_field_records_a_taken_chord_without_an_error() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    app.recorders.get_mut(&Action::Back).unwrap().begin();
    let input = PhysicalInput::Key {
        key: PhysicalKeyCode::KeyR,
        mods: refresh.modifiers(),
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    };
    assert!(app.record_key(Action::Back, &input));

    let recorder = app.recorders.get(&Action::Back).unwrap();
    assert!(recorder.error().is_none(), "the field shows no error");
    assert!(!recorder.is_recording(), "the field stops recording");
    assert_eq!(app.keybinds.chord(Action::Back), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&back));
}

#[test]
fn a_moved_shortcut_runs_the_edited_command() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    app.set_binding(Action::Rename, Some(&refresh)).unwrap();

    let new = event_for(&app, Action::Rename, Key::Command('r'));
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "the taken keys now run the edited command"
    );
    app.close_sheet();

    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let old = event_for(&app, Action::Refresh, Key::Function(2));
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    assert!(app.sheet.is_none(), "the old keys no longer rename");
    app.settle_scan();
    assert!(
        names(&app).contains(&"late.txt"),
        "the old keys now run the other command"
    );
}

#[test]
fn a_command_back_on_its_default_leaves_no_line_in_the_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f2: Shortcut = "f2".parse().unwrap();
    let copy = app.keybinds.chord(Action::Copy).cloned().unwrap();

    app.set_binding(Action::Rename, Some(&copy)).unwrap();
    assert_eq!(app.keybinds.chord(Action::Copy), Some(&f2));

    app.set_binding(Action::Copy, Some(&copy)).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "the default needs no line: {text}"
    );
    assert!(!text.contains("copy"), "the default needs no line: {text}");
    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Keybinds::defaults().chord(Action::Rename)
    );
    assert_eq!(
        app.keybinds.chord(Action::Copy),
        Keybinds::defaults().chord(Action::Copy)
    );
}

#[test]
fn a_command_that_loses_its_shortcut_writes_an_empty_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    app.set_binding(Action::Rename, None).unwrap();
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();

    app.set_binding(Action::Rename, Some(&refresh)).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("refresh \"\""),
        "the other command lost its shortcut: {text}"
    );
    assert_eq!(app.keybinds.chord(Action::Refresh), None);
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Refresh), None);
    assert_eq!(saved.chord(Action::Rename), Some(&refresh));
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
