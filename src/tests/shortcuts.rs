use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::{Action, Keybinds};
use rune::{Key, KeyEvent, Mods, PhysicalInput, ShortcutError, Tx};
use std::fs;

/// Records `chord` in `action`'s field, the way pressing the keys there does.
fn record_chord(app: &mut crate::app::App, action: Action, chord: &rune::Shortcut) {
    app.recorders.entry(action).or_default().begin();
    let event = PhysicalInput::Key {
        key: chord.physical_key(),
        mods: chord.modifiers(),
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    };
    assert!(app.record_key(action, &event), "the field takes the key");
}

/// Records the chord `from` holds into `to`'s field.
fn take_chord(app: &mut crate::app::App, to: Action, from: Action) {
    let chord = app
        .keybinds
        .chord(from)
        .expect("the command is bound")
        .clone();
    record_chord(app, to, &chord);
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
fn a_recorded_chord_moves_the_command_that_had_it() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    take_chord(&mut app, Action::Back, Action::Refresh);

    assert_eq!(app.keybinds.chord(Action::Back), Some(&refresh));
    assert_eq!(
        app.keybinds.chord(Action::Refresh),
        Some(&back),
        "Refresh takes the shortcut Back had"
    );
    assert!(
        app.recorders[&Action::Back].error().is_none(),
        "the field shows no error"
    );
    assert!(app.recorders[&Action::Refresh].error().is_none());
    assert_eq!(
        app.keybinds.keycaps(Action::Back),
        refresh.keycaps(),
        "the edited row shows its new shortcut"
    );
    assert_eq!(
        app.keybinds.keycaps(Action::Refresh),
        back.keycaps(),
        "the other row shows its new shortcut"
    );
}

#[test]
fn the_keybinds_file_holds_both_lines_of_the_move() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    let back = app.keybinds.chord(Action::Back).cloned().unwrap();

    take_chord(&mut app, Action::Back, Action::Refresh);

    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("back \"{refresh}\"")),
        "the edited line is written: {text}"
    );
    assert!(
        text.contains(&format!("refresh \"{back}\"")),
        "the moved line is written too: {text}"
    );
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Back), Some(&refresh));
    assert_eq!(saved.chord(Action::Refresh), Some(&back));
}

#[test]
fn a_command_that_had_no_shortcut_leaves_the_other_cleared() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    assert_eq!(app.keybinds.chord(Action::Reveal), None);

    take_chord(&mut app, Action::Reveal, Action::Refresh);

    assert_eq!(app.keybinds.chord(Action::Reveal), Some(&refresh));
    assert_eq!(app.keybinds.chord(Action::Refresh), None);
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(&format!("reveal \"{refresh}\"")),
        "the edited line is written: {text}"
    );
    assert!(
        text.contains("refresh \"\""),
        "a lost shortcut is an empty line: {text}"
    );
    assert_eq!(saved_keybinds(&dir).chord(Action::Refresh), None);
}

#[test]
fn a_command_back_on_its_default_takes_its_line_out() {
    let dir = fixture();
    let (mut app, path) = app_in_config_dir(&dir);
    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();

    take_chord(&mut app, Action::Rename, Action::Refresh);
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&refresh));

    let f2 = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    record_chord(&mut app, Action::Rename, &f2);

    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Keybinds::defaults().chord(Action::Rename)
    );
    assert_eq!(app.keybinds.chord(Action::Refresh), Some(&refresh));
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "Rename is back on its default, so its line is gone: {text}"
    );
    assert!(
        !text.contains("refresh"),
        "Refresh is back on its default too: {text}"
    );
}

#[test]
fn the_taken_chord_runs_the_command_that_took_it() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    let refresh = app.keybinds.chord(Action::Refresh).cloned().unwrap();
    take_chord(&mut app, Action::Rename, Action::Refresh);

    // The keys Rename took no longer run Refresh, so the listing stays as stale as it was.
    fs::write(dir.path().join("late.txt"), "late").unwrap();
    let new = KeyEvent {
        key: Key::Command('r'),
        mods: refresh.modifiers(),
    };
    assert!(crate::app::on_key(&mut app, &new, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Rename));
    app.close_sheet();
    app.settle_scan();
    assert!(
        !names(&app).contains(&"late.txt"),
        "Refresh did not run on the keys Rename took"
    );

    // F2 belonged to Rename and now belongs to Refresh, so it no longer renames.
    let old = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    crate::app::on_key(&mut app, &old, &mut tx);
    assert!(app.sheet.is_none(), "F2 no longer opens Rename");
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
