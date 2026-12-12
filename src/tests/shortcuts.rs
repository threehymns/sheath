use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use actions_ui::KeybindHost;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, ShortcutError, Tx};
use std::fs;

fn chord(text: &str) -> rune::Shortcut {
    text.parse().expect("the test's chord parses")
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn key(key: PhysicalKeyCode, mods: Mods, pressed: bool) -> PhysicalInput {
    PhysicalInput::Key {
        key,
        mods,
        pressed,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    }
}

/// Records Ctrl plus `key` on `action`'s field, the way a press in the Shortcuts card does.
fn record_ctrl(app: &mut crate::app::App, action: Action, key_code: PhysicalKeyCode) {
    let mods = ctrl();
    app.begin_recording(action);
    app.record_key(action, &PhysicalInput::Modifiers(mods));
    app.record_key(action, &key(key_code, mods, true));
    app.record_key(action, &key(key_code, mods, false));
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
fn a_taken_shortcut_moves_to_the_command_that_takes_it() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    record_ctrl(&mut app, Action::Rename, PhysicalKeyCode::KeyC);
    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Some(&chord("ctrl+c")),
        "the edited command takes the keys just recorded"
    );
    assert_eq!(
        app.keybinds.chord(Action::Copy),
        Some(&chord("f2")),
        "the command that held them takes the shortcut Rename had"
    );
    let recorder = app.recorder(Action::Rename).expect("Rename has a field");
    assert!(recorder.error().is_none(), "the field shows no error");
    assert!(recorder.refused().is_none());
    assert!(!recorder.is_recording(), "the field leaves recording mode");

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("rename \"ctrl+c\""), "{text}");
    assert!(text.contains("copy \"f2\""), "{text}");
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&chord("ctrl+c")));
    assert_eq!(saved.chord(Action::Copy), Some(&chord("f2")));

    let old = event_for(&app, Action::Rename, Key::Command('c'));
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "the old Copy keys run Rename now"
    );
    app.close_sheet();

    let new = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    assert!(app.clipboard.is_none());
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert!(app.sheet.is_none(), "f2 no longer renames");
    assert!(app.clipboard.is_some(), "f2 copies now");
}

#[test]
fn a_command_with_no_shortcut_takes_the_keys_and_the_other_loses_them() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);

    assert_eq!(app.keybinds.chord(Action::Reveal), None);
    record_ctrl(&mut app, Action::Reveal, PhysicalKeyCode::KeyR);
    assert_eq!(app.keybinds.chord(Action::Reveal), Some(&chord("ctrl+r")));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        None,
        "Refresh had no shortcut of its own to trade for"
    );
    assert!(app.recorder(Action::Reveal).unwrap().error().is_none());

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("reveal \"ctrl+r\""), "{text}");
    assert!(
        text.contains("refresh \"\""),
        "a lost shortcut keeps an empty line: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Reveal), Some(&chord("ctrl+r")));
    assert_eq!(saved.chord(Action::Refresh), None);
}

#[test]
fn a_command_back_on_its_default_leaves_no_line_in_the_file() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);

    app.swap_binding(Action::Rename, Some(&chord("ctrl+c")));
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("rename \"ctrl+c\""), "{text}");
    assert!(text.contains("copy \"f2\""), "{text}");

    app.swap_binding(Action::Rename, Some(&chord("f2")));
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "Rename is on its default again, so its line goes: {text}"
    );
    assert!(
        !text.contains("copy"),
        "Copy is back on Ctrl+C, its default: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert!(!saved.is_custom(Action::Rename));
    assert!(!saved.is_custom(Action::Copy));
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
