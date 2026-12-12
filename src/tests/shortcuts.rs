use super::helpers::*;
use crate::app::{App, SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, ShortcutError, Tx};
use std::fs;

fn record(app: &mut App, action: Action, key: PhysicalKeyCode, mods: Mods) {
    app.recorders
        .get_mut(&action)
        .expect("every action has a recorder")
        .begin();
    for pressed in [true, false] {
        app.record_key(
            action,
            &PhysicalInput::Key {
                key,
                mods,
                pressed,
                repeat: false,
                text: None,
                consumed_mods: Mods::default(),
            },
        );
    }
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
fn a_taken_shortcut_moves_instead_of_being_refused() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f2: rune::Shortcut = "f2".parse().unwrap();
    let old_refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();

    record(
        &mut app,
        Action::Refresh,
        PhysicalKeyCode::F2,
        Mods::default(),
    );

    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&f2));
    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Some(&old_refresh),
        "Rename takes the shortcut Refresh had"
    );
    let recorder = &app.recorders[&Action::Refresh];
    assert!(!recorder.is_recording(), "the change ends the recording");
    assert!(recorder.error().is_none(), "the field shows no error");
    assert!(recorder.refused().is_none(), "and holds no refused chord");

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("refresh \"{f2}\"")),
        "the file holds the new shortcut: {text}"
    );
    assert!(
        text.contains(&format!("rename \"{old_refresh}\"")),
        "and the moved one: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Refresh), Some(&f2));
    assert_eq!(saved.chord(Action::Rename), Some(&old_refresh));
}

#[test]
fn a_command_that_loses_its_shortcut_keeps_an_empty_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();

    record(
        &mut app,
        Action::InvertSelection,
        PhysicalKeyCode::KeyR,
        refresh.modifiers(),
    );

    assert_eq!(app.keybinds.chord(Action::InvertSelection), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        None,
        "Refresh had no shortcut to take back"
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("refresh \"\""),
        "a lost shortcut is written as a cleared one: {text}"
    );
    assert!(
        text.contains(&format!("invert-selection \"{refresh}\"")),
        "{text}"
    );
    assert_eq!(saved_keybinds(&dir).chord(Action::Refresh), None);
}

#[test]
fn a_command_back_on_its_default_shortcut_has_no_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f2: rune::Shortcut = "f2".parse().unwrap();
    let f5: rune::Shortcut = "f5".parse().unwrap();

    // Rename moves off F2, so Back can hold the key Rename starts on.
    app.set_binding(Action::Rename, Some(&f5)).unwrap();
    record(&mut app, Action::Back, PhysicalKeyCode::F2, Mods::default());
    assert_eq!(app.keybinds.chord(Action::Back), Some(&f2));

    // Back takes F5, and Rename gets its own default back.
    record(&mut app, Action::Back, PhysicalKeyCode::F5, Mods::default());
    assert_eq!(app.keybinds.chord(Action::Back), Some(&f5));
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&f2));

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "a command on its default needs no line: {text}"
    );
    assert!(text.contains(&format!("back \"{f5}\"")), "{text}");
    assert!(!saved_keybinds(&dir).is_custom(Action::Rename));
    assert_eq!(saved_keybinds(&dir).chord(Action::Back), Some(&f5));
}

#[test]
fn the_moved_keys_run_the_new_command_and_not_the_old_one() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    record(
        &mut app,
        Action::Rename,
        PhysicalKeyCode::KeyR,
        refresh.modifiers(),
    );
    let old = KeyEvent {
        key: Key::Command('r'),
        mods: refresh.modifiers(),
    };
    assert!(
        !app.keybinds.matches(Action::Refresh, &old),
        "the old keys no longer run Refresh"
    );
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "the new keys run Rename"
    );
    app.close_sheet();

    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let moved = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    assert!(crate::app::on_key(&mut app, &moved, &mut tx));
    app.settle_scan();
    assert!(
        names(&app).contains(&"late.txt"),
        "the shortcut Rename had now runs Refresh"
    );
}

#[test]
fn the_settings_rows_show_the_moved_shortcuts_and_no_error() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    click(&mut rt, "record-refresh-field");
    press(&mut rt, PhysicalKeyCode::F2);

    let f2: rune::Shortcut = "f2".parse().unwrap();
    assert_eq!(rt.state.keybinds.chord(Action::Refresh), Some(&f2));
    assert!(
        rt.state
            .keybinds
            .chord(Action::Rename)
            .is_some_and(|chord| chord != &f2),
        "Rename takes the shortcut Refresh had"
    );

    let message = rune_kit::shortcut_error_message(&ShortcutError::Conflict, Some(&f2));
    let elements = rt.elements();
    assert!(
        elements
            .iter()
            .all(|e| e.text.as_deref() != Some(message.as_str())),
        "the field shows no error: {message}"
    );
    for action in [Action::Refresh, Action::Rename] {
        let first = rt.state.keybinds.keycaps(action)[0].clone();
        let drawn = elements.iter().any(|e| {
            e.path.contains(&format!("/record-{}-field/", action.id()))
                && e.path.ends_with("/keycap0/cap/face/label")
                && e.text.as_deref() == Some(first.as_str())
        });
        assert!(drawn, "{} shows {first:?} at once", action.id());
    }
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
