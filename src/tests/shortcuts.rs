use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use actions_ui::KeybindHost;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, ShortcutError, Tx};
use std::fs;

/// One press of a physical key with the modifiers held for it.
fn typed(key: PhysicalKeyCode, mods: Mods) -> PhysicalInput {
    PhysicalInput::Key {
        key,
        mods,
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    }
}

/// The keycap labels a row's field draws.
fn drawn_keycaps(rt: &rune::Runtime<crate::app::App>, action: Action) -> Vec<String> {
    let tray = format!("/record-{}-keys/", action.id());
    rt.elements()
        .iter()
        .filter(|e| e.path.contains(&tray) && e.path.ends_with("/cap/face/label"))
        .filter_map(|e| e.text.clone())
        .collect()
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
fn a_taken_chord_moves_to_the_edited_command_and_its_holder_takes_the_old_one() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let f5: rune::Shortcut = "f5".parse().unwrap();
    app.set_binding(Action::Rename, Some(&f5)).unwrap();

    app.begin_recording(Action::Rename);
    assert!(app.record_key(
        Action::Rename,
        &typed(PhysicalKeyCode::KeyR, refresh.modifiers())
    ));

    assert!(
        app.recorders[&Action::Rename].error().is_none(),
        "the field shows no error"
    );
    assert!(!app.recorders[&Action::Rename].is_recording());
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&f5));

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(&format!("rename \"{refresh}\"")), "{text}");
    assert!(text.contains(&format!("refresh \"{f5}\"")), "{text}");
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&refresh));
    assert_eq!(saved.chord(Action::Refresh), Some(&f5));

    // The keys that moved run the edited command, and no longer run the one that held them.
    let mut tx = Tx::default();
    app.select_id("f:notes.md");
    let now = KeyEvent {
        key: Key::Command('r'),
        mods: refresh.modifiers(),
    };
    assert!(app.keybinds.matches(Action::Rename, &now));
    assert!(!app.keybinds.matches(Action::Refresh, &now));
    assert!(crate::app::on_key(&mut app, &now, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
}

#[test]
fn a_command_whose_chord_moves_to_an_unbound_command_loses_its_shortcut() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    assert_eq!(app.keybinds.chord(Action::InvertSelection), None);

    app.begin_recording(Action::InvertSelection);
    app.record_key(
        Action::InvertSelection,
        &typed(PhysicalKeyCode::KeyR, refresh.modifiers()),
    );

    assert!(
        app.recorders[&Action::InvertSelection].error().is_none(),
        "the field shows no error"
    );
    assert_eq!(app.keybinds.chord(Action::InvertSelection), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), None);

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("refresh \"\""),
        "a lost shortcut is an empty line: {text}"
    );
    assert!(
        text.contains(&format!("invert-selection \"{refresh}\"")),
        "{text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Refresh), None);
    assert_eq!(saved.chord(Action::InvertSelection), Some(&refresh));
}

#[test]
fn a_command_put_back_on_its_default_has_no_line_in_the_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let f5: rune::Shortcut = "f5".parse().unwrap();
    // Refresh leaves its default behind, and Rename takes the chord it left free.
    app.set_binding(Action::Refresh, Some(&f5)).unwrap();
    app.set_binding(Action::Rename, Some(&refresh)).unwrap();

    app.begin_recording(Action::Rename);
    app.record_key(Action::Rename, &typed(PhysicalKeyCode::F5, Mods::default()));

    assert_eq!(app.keybinds.chord(Action::Rename), Some(&f5));
    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&refresh));
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("refresh"),
        "a chord back on its default has no line: {text}"
    );
    assert!(text.contains(&format!("rename \"{f5}\"")), "{text}");
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Refresh), Some(&refresh));
    assert_eq!(saved.chord(Action::Rename), Some(&f5));
}

#[test]
fn a_moved_chord_shows_in_both_fields_at_once_and_never_errors() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let f5: rune::Shortcut = "f5".parse().unwrap();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.set_binding(Action::Rename, Some(&f5)).unwrap();

    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    click(&mut rt, "record-rename-field");
    assert!(rt.state.recorders[&Action::Rename].is_recording());

    rt.physical_input(PhysicalInput::Modifiers(refresh.modifiers()));
    for pressed in [true, false] {
        rt.physical_input(PhysicalInput::Key {
            key: PhysicalKeyCode::KeyR,
            mods: refresh.modifiers(),
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        });
        rt.frame(0.1);
    }
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);

    assert_eq!(rt.state.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(rt.state.keybinds.chord(Action::Refresh), Some(&f5));
    assert!(
        rt.state.recorders[&Action::Rename].error().is_none(),
        "the field shows no error"
    );
    assert_eq!(
        drawn_keycaps(&rt, Action::Rename),
        rt.state.keybinds.keycaps(Action::Rename),
        "the edited row shows the chord it took"
    );
    assert_eq!(
        drawn_keycaps(&rt, Action::Refresh),
        rt.state.keybinds.keycaps(Action::Refresh),
        "the other row shows the chord it gave up in the same frame"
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
