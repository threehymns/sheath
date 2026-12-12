use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, ShortcutError, Tx};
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
fn a_chord_another_command_uses_is_refused() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    // The kernel still refuses a conflict; the editor moves the chord with `swap` instead.
    assert_eq!(
        app.keybinds.set(Action::Back, Some(&refresh)),
        Err(ShortcutError::Conflict)
    );
    assert_eq!(app.keybinds.chord(Action::Back), Some(&back));
}

#[test]
fn a_taken_shortcut_moves_to_the_edited_command() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let rename = app.keybinds.chord(Action::Rename).cloned().unwrap();

    app.set_binding(Action::Rename, Some(&refresh)).unwrap();

    assert_eq!(app.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&rename));

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("rename \"{refresh}\"")),
        "the edited command has the chord: {text}"
    );
    assert!(
        text.contains(&format!("refresh \"{rename}\"")),
        "the other command has the old one: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&refresh));
    assert_eq!(saved.chord(Action::Refresh), Some(&rename));
}

#[test]
fn the_new_chord_runs_the_edited_command_and_not_the_old_one() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    app.set_binding(Action::Rename, Some(&refresh)).unwrap();

    let new = KeyEvent {
        key: Key::Command('r'),
        mods: refresh.modifiers(),
    };
    assert!(app.keybinds.matches(Action::Rename, &new));
    assert!(!app.keybinds.matches(Action::Refresh, &new));
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
}

#[test]
fn taking_a_chord_with_nothing_to_give_clears_the_other_command() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    assert_eq!(app.keybinds.chord(Action::Reveal), None);

    app.set_binding(Action::Reveal, Some(&refresh)).unwrap();

    assert_eq!(app.keybinds.chord(Action::Reveal), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), None);
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("refresh \"\""),
        "the command that lost its shortcut says so: {text}"
    );
    assert!(
        text.contains(&format!("reveal \"{refresh}\"")),
        "the edited command has the chord: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Refresh), None);
    assert_eq!(saved.chord(Action::Reveal), Some(&refresh));
}

#[test]
fn a_command_swapped_back_to_its_default_loses_its_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f5: rune::Shortcut = "f5".parse().unwrap();
    let copy = Keybinds::defaults().chord(Action::Copy).cloned().unwrap();

    app.set_binding(Action::Copy, Some(&f5)).unwrap();
    app.set_binding(Action::Rename, Some(&copy)).unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains("copy \"f5\""));

    app.set_binding(Action::Rename, Some(&f5)).unwrap();
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&f5));
    assert_eq!(app.keybinds.chord(Action::Copy), Some(&copy));
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("copy"),
        "the command back on its default has no line: {text}"
    );
    assert!(text.contains("rename \"f5\""), "{text}");
    assert_eq!(
        saved_keybinds(&dir).chord(Action::Copy),
        Keybinds::defaults().chord(Action::Copy)
    );
}

#[test]
fn the_field_and_the_other_row_show_the_moved_shortcut() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    click(&mut rt, "record-rename-field");

    let refresh = Keybinds::defaults()
        .chord(Action::Refresh)
        .cloned()
        .unwrap();
    let rename = Keybinds::defaults().chord(Action::Rename).cloned().unwrap();
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    for pressed in [true, false] {
        rt.physical_input(PhysicalInput::Key {
            key: PhysicalKeyCode::KeyR,
            mods: ctrl,
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        });
        rt.frame(0.1);
    }

    assert_eq!(rt.state.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(rt.state.keybinds.chord(Action::Refresh), Some(&rename));
    assert!(
        rt.state.recorders[&Action::Rename].error().is_none(),
        "the field shows no error"
    );

    let rename_first = rt.state.keybinds.keycaps(Action::Rename)[0].clone();
    let refresh_first = rt.state.keybinds.keycaps(Action::Refresh)[0].clone();
    let elements = rt.elements();
    let drawn = |action: Action, first: &str| {
        elements.iter().any(|e| {
            e.path.contains(&format!("/record-{}-field/", action.id()))
                && e.path.ends_with("/keycap0/cap/face/label")
                && e.text.as_deref() == Some(first)
        })
    };
    assert!(
        drawn(Action::Rename, &rename_first),
        "the edited row shows the new chord"
    );
    assert!(
        drawn(Action::Refresh, &refresh_first),
        "the other row shows its moved chord at the same time"
    );
    let conflict = rune_kit::shortcut_error_message(&ShortcutError::Conflict, None);
    assert!(
        elements
            .iter()
            .all(|e| e.text.as_deref() != Some(conflict.as_str())),
        "no row shows a conflict error"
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
