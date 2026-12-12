use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Tx};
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
fn a_taken_chord_moves_to_the_edited_command() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    assert_eq!(app.set_binding(Action::Back, Some(&refresh)), Ok(()));
    assert_eq!(
        app.keybinds.chord(Action::Back),
        Some(&refresh),
        "the edited command takes the chord it recorded"
    );
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Some(&back),
        "the other command takes the chord the edited one gave up"
    );
    assert!(
        app.recorders[&Action::Back].error().is_none(),
        "the field shows no error"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("back \"{refresh}\"")),
        "the file has the new chord: {text}"
    );
    assert!(
        text.contains(&format!("refresh \"{back}\"")),
        "the file has the chord it moved to: {text}"
    );
}

#[test]
fn an_unbound_command_taking_a_chord_leaves_the_other_unbound() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    assert_eq!(
        app.keybinds.chord(Action::InvertSelection),
        None,
        "Invert Selection starts unbound"
    );

    assert_eq!(
        app.set_binding(Action::InvertSelection, Some(&refresh)),
        Ok(())
    );
    assert_eq!(app.keybinds.chord(Action::InvertSelection), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        None,
        "the other command had nowhere to move its chord, so it loses it"
    );

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("invert-selection \"{refresh}\"")),
        "the file has the new chord: {text}"
    );
    assert!(
        text.contains("refresh \"\""),
        "a lost shortcut is an empty line: {text}"
    );
}

#[test]
fn a_command_back_on_its_default_keeps_no_line() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let f2 = app.keybinds.chord(Action::Rename).cloned().unwrap();
    let copy = app.keybinds.chord(Action::Copy).cloned().unwrap();

    app.set_binding(Action::Copy, Some(&f2)).unwrap();
    assert_eq!(app.keybinds.chord(Action::Copy), Some(&f2));
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&copy));
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains(&format!("copy \"{f2}\"")),
        "the moved command's new chord is in the file"
    );

    app.set_binding(Action::Copy, Some(&copy)).unwrap();
    assert_eq!(app.keybinds.chord(Action::Copy), Some(&copy));
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&f2));
    assert!(!app.keybinds.is_custom(Action::Copy));
    assert!(!app.keybinds.is_custom(Action::Rename));

    let text = fs::read_to_string(&path).unwrap();
    for id in ["copy ", "rename "] {
        assert!(
            !text.lines().any(|line| line.trim_start().starts_with(id)),
            "a command back on its default keeps no line: {text}"
        );
    }
}

#[test]
fn the_swapped_chords_run_their_new_commands() {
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
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "the new keys rename, so they no longer refresh"
    );
    app.close_sheet();

    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let old = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    assert!(crate::app::on_key(&mut app, &old, &mut tx));
    app.settle_scan();
    assert!(app.sheet.is_none(), "the old keys no longer rename");
    assert!(
        names(&app).contains(&"late.txt"),
        "F2 refreshes now that Refresh holds it"
    );
}

#[test]
fn recording_a_taken_chord_moves_it_between_the_rows() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    let refresh = rt.state.keybinds.chord(Action::Refresh).cloned().unwrap();
    let rename = rt.state.keybinds.chord(Action::Rename).cloned().unwrap();

    click(&mut rt, "record-rename-field");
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
            consumed_mods: ctrl,
        });
        rt.frame(0.1);
    }

    assert_eq!(rt.state.keybinds.chord(Action::Rename), Some(&refresh));
    assert_eq!(rt.state.keybinds.chord(Action::Refresh), Some(&rename));
    assert!(
        rt.state.recorders[&Action::Rename].error().is_none(),
        "the field shows no error"
    );
    assert!(
        rt.find("keybind-error").is_none(),
        "the card says nothing went wrong"
    );
    assert!(
        rt.find("reset-binding-refresh").is_some(),
        "Refresh holds a chord that is not its default"
    );

    for field in ["record-rename-field", "record-refresh-field"] {
        let action = if field.contains("rename") {
            Action::Rename
        } else {
            Action::Refresh
        };
        let cap = rt.state.keybinds.keycaps(action)[0].clone();
        let drawn = rt.elements().iter().any(|e| {
            e.path.contains(&format!("/{field}/"))
                && e.path.ends_with("/keycap0/cap/face/label")
                && e.text.as_deref() == Some(cap.as_str())
        });
        assert!(drawn, "{field} shows its new chord {cap:?}");
    }

    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&refresh));
    assert_eq!(saved.chord(Action::Refresh), Some(&rename));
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
