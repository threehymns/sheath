//! The picker window's chrome: the field's size, the filter sheet, and the pane a picker hides.

use super::support::{documents, encoding, markdown, reencode, request};
use crate::app::App;
use crate::app::pick::{Mode, Pick, Request};
use crate::keybinds::Action;
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods, Runtime};

fn type_text(rt: &mut Runtime<App>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
}

#[test]
fn a_sheet_keeps_the_chords_from_the_rows_behind_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        filters: vec![documents()],
        ..request(Mode::Open, true)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:notes.md");
    assert_eq!(rt.state.selection_len(), 1);
    rt.state.toggle_pick_menu();
    rt.frame(0.1);
    assert!(rt.state.pick.as_ref().is_some_and(|pick| pick.menu));

    let select_all = event_for(&rt.state, Action::SelectAll, Key::Command('a'));
    rt.key(select_all);
    rt.frame(0.1);
    assert_eq!(
        rt.state.selection_len(),
        1,
        "the sheet kept the chord from the rows behind it"
    );
    assert!(
        rt.state.pick.as_ref().is_some_and(|pick| pick.menu),
        "and stays open"
    );
}

#[test]
fn a_picker_creates_a_folder_from_the_footer_and_selects_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-new-folder");
    rt.state.settle_scan();
    rt.frame(0.1);
    assert!(dir.path().join("New Folder").is_dir());
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:New Folder"),
        "the folder it made is the row it chose"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("New Folder")],
        "so a folder dialog can answer with it"
    );
    assert_eq!(rt.state.pick_name().text, "New Folder");
}

#[test]
fn a_folder_dialog_answers_with_the_folder_it_made_over_a_typed_prefix() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "New");
    click(&mut rt, "pick-new-folder");
    rt.state.settle_scan();
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "New Folder",
        "the folder just made takes the field from the text typed before it"
    );
    assert!(
        rt.state.pick_name().focused,
        "and the keyboard goes back to the field, not the button that was pressed"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("New Folder")],
        "so Accept answers the folder, not the prefix"
    );
}

#[test]
fn an_open_dialog_enters_the_folder_it_made_over_a_typed_prefix() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "New");
    click(&mut rt, "pick-new-folder");
    rt.state.settle_scan();
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "New Folder");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, dir.path().join("New Folder"));
}

#[test]
fn a_save_keeps_the_typed_name_when_it_makes_a_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "report.txt");
    click(&mut rt, "pick-new-folder");
    rt.state.settle_scan();
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, dir.path().join("New Folder"));
    assert_eq!(
        rt.state.pick_name().text,
        "report.txt",
        "the name being saved is still the name"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("New Folder").join("report.txt")],
        "and it now names a file inside the folder just made"
    );
}

#[test]
fn a_new_folder_answers_before_the_rescan_lands() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.select_id("f:alpha");

    // No frame and no settle: the old folder is still the row on screen and the reload that
    // selects the new one has not landed, which is the window the answer must survive.
    app.new_folder(&mut rune::Tx::default());
    assert_eq!(app.pick_name().text, "New Folder");
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("New Folder")],
        "the folder just made, not the one that was chosen before it"
    );
}

#[test]
fn an_open_dialogs_button_enters_the_folder_it_names() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    assert!(
        rt.state.pick_answer().is_empty(),
        "a folder is no open answer"
    );
    click(&mut rt, "pick-accept");
    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "the button steps into the folder Return would"
    );
    assert!(rt.state.pick.is_some(), "the dialog stays open");
}

#[test]
fn a_save_enters_the_folder_the_footer_creates() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-new-folder");
    rt.state.settle_scan();
    rt.frame(0.1);
    assert_eq!(
        rt.state.cwd,
        dir.path().join("New Folder"),
        "the name about to be saved belongs inside the folder just made"
    );
    assert!(rt.state.pick.is_some(), "the dialog stays open");
    assert!(rt.state.pick_name().text.is_empty());
}

#[test]
fn the_new_folder_chord_reaches_a_picker() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let new_folder = event_for(&rt.state, Action::NewFolder, Key::Text("n".into()));
    rt.key(new_folder);
    rt.state.settle_scan();
    rt.frame(0.1);
    assert!(dir.path().join("New Folder").is_dir());
}

#[test]
fn every_mode_draws_the_name_or_path_field() {
    for mode in [Mode::Open, Mode::Save, Mode::Folder] {
        let dir = fixture();
        let mut app = app(&dir);
        app.pick = Some(Pick::new(&request(mode, false)));
        let mut rt = runtime(app);
        rt.frame(0.0);
        assert!(
            rt.presented("pick-name").is_some(),
            "{mode:?} mode has no field"
        );
    }
}

#[test]
fn the_save_field_fills_the_footer_beside_the_buttons() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (field, _) = rt
        .presented("pick-name")
        .expect("the name field is on screen");
    let (cancel, _) = rt
        .presented("pick-cancel")
        .expect("the cancel button is on screen");
    assert!(
        field[2] > 400.0,
        "the field grows past the old 280pt measure: {}",
        field[2]
    );
    assert!(
        field[0] + field[2] <= cancel[0],
        "the field stops where the buttons start: {} + {} > {}",
        field[0],
        field[2],
        cancel[0]
    );
}

#[test]
fn a_boolean_choice_draws_a_switch_that_flips_with_a_click() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        choices: vec![reencode()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        rt.presented("pick-choice-0").is_some(),
        "the request's check button is on screen"
    );
    click(&mut rt, "pick-choice-0");
    assert_eq!(
        rt.state.pick.as_ref().map(|pick| pick.choices[0].value()),
        Some("false".to_owned()),
        "a click turns the protocol's check button off"
    );
}

#[test]
fn a_combo_choice_picks_one_of_its_values_from_a_sheet() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut choice = encoding();
    choice.selected = String::new();
    app.pick = Some(Pick::new(&Request {
        choices: vec![choice],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-choice-0");
    assert_eq!(
        rt.state.pick.as_ref().and_then(|pick| pick.choice_menu),
        Some(0),
        "the combo's button opens the sheet of its values"
    );
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick.as_ref().map(|pick| pick.choice_at),
        Some(1),
        "Down walks the sheet"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let pick = rt.state.pick.as_ref().expect("still a picker");
    assert!(pick.choice_menu.is_none(), "Return closes the sheet");
    assert_eq!(
        pick.choices[0].value(),
        "latin1",
        "and the choice answers the value Return was on"
    );
}

#[test]
fn two_choice_controls_share_the_line_the_request_asks_for() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        choices: vec![encoding(), reencode()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (combo, _) = rt
        .presented("pick-choice-0")
        .expect("the combo is on screen");
    let (check, _) = rt
        .presented("pick-choice-1")
        .expect("the check button is on screen");
    assert!(
        combo[0] + combo[2] <= check[0],
        "the controls sit side by side without overlapping: {} + {} > {}",
        combo[0],
        combo[2],
        check[0]
    );
    assert_eq!(
        rt.state.pick.as_ref().map(|pick| pick.choices.len()),
        Some(2),
        "and the request's choices are still the ones the picker holds"
    );
}

#[test]
fn more_choices_than_fit_stay_reachable_side_by_side() {
    let dir = fixture();
    let mut app = app(&dir);
    let choices: Vec<_> = (0..20)
        .map(|at| {
            let mut choice = reencode();
            choice.id = format!("choice-{at}");
            choice.label = format!("A choice that needs room {at}");
            choice
        })
        .collect();
    app.pick = Some(Pick::new(&Request {
        choices,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (first, _) = rt
        .presented("pick-choice-0")
        .expect("the first control is on screen");
    let (last, _) = rt
        .presented("pick-choice-19")
        .expect("the last control is still laid out");
    assert!(
        first[2] > 0.0 && last[2] > 0.0,
        "no control is squeezed to nothing: {} and {}",
        first[2],
        last[2]
    );
    assert!(
        first[0] + first[2] <= last[0],
        "the controls stay side by side instead of overlapping"
    );
    assert!(
        last[0] > 1180.0,
        "the line runs past the window, where it scrolls: {}",
        last[0]
    );

    // And the wheel actually moves it, so the controls past the edge can be reached.
    let (line, _) = rt
        .presented("pick-choices")
        .expect("the choices line is on screen");
    rt.wheel_event(
        rune::WheelEvent::new(-300.0, 0.0).at(line[0] + line[2] * 0.5, line[1] + line[3] * 0.5),
    );
    rt.frame(0.1);
    let (scrolled, _) = rt
        .presented("pick-choice-19")
        .expect("the last control is still laid out");
    assert!(
        scrolled[0] < last[0],
        "the wheel moves the line sideways: {} was {}",
        scrolled[0],
        last[0]
    );
}

#[test]
fn a_picker_writes_no_rule_setting_or_binding() {
    let dir = fixture();
    let config = dir.path().join("config.kdl");
    // KDL reads a backslash as an escape, so a Windows path's separators are doubled.
    let path = dir.path().display().to_string().replace('\\', "\\\\");
    std::fs::write(
        &config,
        format!(
            "settings {{\n    show-hidden #true\n}}\n\
             folder-rule \"first\" {{\n    match path=\"{path}\"\n    layout grid\n}}\n\
             folder-rule \"second\" {{\n    match path=\"/nowhere\"\n    layout list\n}}\n"
        ),
    )
    .unwrap();
    let (mut app, _keybinds) = app_in_config_dir(&dir);
    // A chord the browser wrote: the picker's reset must leave it in the file.
    app.set_binding(Action::Rename, Some(&"f5".parse().unwrap()))
        .expect("f5 is a free chord");
    let keybinds = dir.path().join("keybinds.kdl");
    let before_keybinds = std::fs::read_to_string(&keybinds).unwrap();
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let before = std::fs::read_to_string(&config).unwrap();

    app.delete_rule(0);
    app.move_rule(0, 1);
    app.open_rule_edit(0);
    app.rule_fields_mut()
        .get_mut("name")
        .expect("the name field")
        .text = "renamed".to_owned();
    app.apply_rule_fields();
    app.save_rule_edit();
    app.reset_setting(crate::settings::Setting::ShowHidden);
    app.select_id("f:notes.md");
    app.pin_entry(false);
    app.reset_binding(Action::Rename);

    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        before,
        "the dialog writes nothing to the file the browser reads"
    );
    assert_eq!(
        std::fs::read_to_string(&keybinds).unwrap(),
        before_keybinds,
        "and nothing to the keybinds file"
    );
}

#[test]
fn escape_and_the_scrim_close_a_combo_sheet_without_cancelling_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut choice = encoding();
    choice.selected = String::new();
    app.pick = Some(Pick::new(&Request {
        choices: vec![choice],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-choice-0");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    let pick = rt.state.pick.as_ref().expect("the dialog stays open");
    assert!(pick.choice_menu.is_none(), "Escape closes the sheet");
    assert!(pick.ask.is_none(), "and does not cancel the dialog");
    assert_eq!(
        pick.choices[0].value(),
        "utf8",
        "and the choice keeps the value it started on"
    );

    click(&mut rt, "pick-choice-0");
    click(&mut rt, "pick-choice-scrim");
    let pick = rt.state.pick.as_ref().expect("the dialog stays open");
    assert!(pick.choice_menu.is_none(), "the scrim closes the sheet");
    assert!(pick.ask.is_none(), "and does not cancel the dialog");
}

#[test]
fn a_picker_draws_no_handle_for_the_terminal_it_hides() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(rt.state.term.is_open(), "the remembered terminal is open");
    assert!(
        rt.find("terminal-grip").is_none(),
        "a picker draws no resize edge for a pane it does not show"
    );
}

#[test]
fn the_filter_sheet_walks_and_picks_with_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![documents(), markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-filter");
    assert!(
        rt.state.pick.as_ref().is_some_and(|pick| pick.menu),
        "the dropdown opened the sheet"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick.as_ref().map(|pick| pick.menu_at),
        Some(1),
        "Down walks the sheet instead of closing it"
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let pick = rt.state.pick.as_ref().expect("still a picker");
    assert!(!pick.menu, "Return closes the sheet");
    assert_eq!(pick.filter, 1, "Return picks the row it is on");
}

#[test]
fn the_rules_tab_is_read_only_while_a_picker_is_open() {
    let dir = fixture();
    std::fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/a\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (mut app, _keybinds) = app_in_config_dir(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.settings = Some(crate::app::SettingsTab::Rules);
    let mut rt = runtime(app);
    rt.frame(0.05);

    assert!(
        rt.find("rules-read-only").is_some(),
        "the tab says editing is unavailable while the picker is open"
    );
    assert!(
        rt.find("add-folder-rule").is_none() && rt.find("add-entry-rule").is_none(),
        "no rule can be added"
    );
    assert!(
        rt.find("delete-rule-0").is_none(),
        "and no rule can be deleted"
    );
    click(&mut rt, "rule-here-0");
    assert!(
        rt.state.rule_edit.is_none(),
        "a press on a row opens no form"
    );
}
