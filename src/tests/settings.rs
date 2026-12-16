use super::helpers::*;
use crate::app::{App, SettingsTab};
use crate::keybinds::{Action, Keybinds};
use crate::settings::{Setting, Settings};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};
use std::fs;

#[test]
fn done_sits_in_the_dialogs_corner_outside_the_panel() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");

    let (dialog, _) = rt.presented("settings-dialog").expect("the dialog is up");
    let (panel, _) = rt.presented("settings-panel").expect("the panel is up");
    let (done, _) = rt.presented("close-settings").expect("Done is up");
    let (cut, _) = rt
        .presented("corner-cut")
        .expect("the panel's corner is cut");
    let inset = dialog[0] + dialog[2] - (panel[0] + panel[2]);
    assert!(
        (done[0] + done[2] - (dialog[0] + dialog[2] - inset)).abs() < 0.6
            && (done[1] - (dialog[1] + inset)).abs() < 0.6,
        "Done sits in the dialog's top-right corner: {done:?} against {dialog:?}"
    );
    assert!(
        cut[0] < done[0] && cut[1] + cut[3] > done[1] + done[3],
        "the cut reaches around Done's left and bottom edges: {cut:?} against {done:?}"
    );
    assert!(
        (cut[0] + cut[2] - (panel[0] + panel[2])).abs() < 0.6,
        "the cut ends on the panel's right edge: {cut:?} against {panel:?}"
    );
    assert!(
        (cut[2] - (done[2] + 8.0 + 8.0)).abs() < 0.6,
        "the cut is Done plus its gap and the panel corner's radius: {cut:?} against {done:?}"
    );
    assert!(
        rt.find("settings-footer").is_none(),
        "the page has no footer, since Done left it"
    );
    assert!(
        rt.find("settings-version").is_some(),
        "the version sits at the rail's foot"
    );
}

#[test]
fn the_settings_panel_has_a_sidebar_of_categories() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert!(rt.find("settings").is_some());
    assert!(
        rt.find("copy-keybinds-path").is_some(),
        "General lists where the keybinds are saved"
    );
    for tab in SettingsTab::ALL {
        assert!(
            rt.find(&format!("settings-tab-{}", tab.id())).is_some(),
            "{} is in the sidebar",
            tab.label()
        );
    }

    click(&mut rt, "settings-tab-keybinds");
    assert_eq!(rt.state.settings, Some(SettingsTab::Keybinds));
    for action in Action::ALL.iter().copied() {
        assert!(
            rt.find(&format!("record-{}-field", action.id())).is_some(),
            "{} has a recorder",
            action.id()
        );
    }
    assert!(
        rt.find("settings-footer").is_none(),
        "Keybinds has no Restore Defaults footer"
    );

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.settings.is_none(), "Escape closes the panel");
    assert!(rt.find("settings").is_none());

    click(&mut rt, "open-settings");
    click(&mut rt, "close-settings");
    assert!(rt.state.settings.is_none());
}

#[test]
fn the_settings_modal_takes_presses_from_the_browser() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    let (x, y) = rt.find("f:alpha").expect("the row is under the dialog");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert!(rt.state.listing.focused().is_none(), "no row was clicked");

    rt.pointer_down(8.0, 8.0);
    rt.pointer_up(8.0, 8.0);
    rt.frame(0.1);
    assert!(rt.state.listing.focused().is_none(), "no row was clicked");
    assert!(
        rt.state.settings.is_none(),
        "the scrim dismissed the settings"
    );
}

#[test]
fn the_general_category_toggles_what_the_browser_shows() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    assert!(!rt.state.show_hidden);
    click(&mut rt, "setting-hidden");
    assert!(rt.state.show_hidden, "the switch shows hidden files");
    click(&mut rt, "setting-inspector");
    assert!(
        !rt.state.inspector.is_open(),
        "the switch hides the inspector"
    );

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("show-hidden #true"), "{config}");
    assert!(config.contains("inspector #false"), "{config}");
}

#[test]
fn the_grid_switch_writes_the_global_setting() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "setting-grid");
    assert!(rt.state.is_grid(), "the switch shows the tiles");
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("grid #true"), "{config}");
    assert!(
        !dir.path().join("views.kdl").exists(),
        "the setting is global, not this folder's"
    );
}

#[test]
fn settings_the_codec_skips_are_reported_and_the_defaults_still_apply() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    bogus #true\n    show-hidden \"yes\"\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the skipped entries raise one toast"
    );
    let notice = &app.notices.entries()[0].options;
    assert_eq!(notice.file, crate::config::CONFIG);
    assert!(
        notice.detail.contains("bogus"),
        "the unknown setting is named: {}",
        notice.detail
    );
    assert!(
        notice.detail.contains("show-hidden"),
        "the non-boolean setting is named: {}",
        notice.detail
    );
    assert!(
        notice.report.contains("what this file holds"),
        "Copy hands over the schema: {}",
        notice.report
    );
    assert!(
        !app.config.show_hidden,
        "the default stands in for the skipped value"
    );
    assert!(
        app.config.inspector,
        "and for the settings the file never named"
    );
}

#[test]
fn retired_scroll_settings_are_not_reported_as_unknown() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    scroll-inertia #true\n    overscroll #false\n    show-hidden #true\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.notices.entries().len(),
        0,
        "retired settings raise no toast"
    );
    assert!(
        app.config.show_hidden,
        "the other settings in the file still load"
    );
}

#[test]
fn keybinds_the_codec_skips_are_reported_and_the_defaults_still_apply() {
    let dir = fixture();
    fs::write(
        dir.path().join("keybinds.kdl"),
        "keybinds {\n    rename \"f3x\"\n    missing \"f4\"\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the skipped entries raise one toast"
    );
    let notice = &app.notices.entries()[0].options;
    assert_eq!(notice.file, crate::config::KEYBINDS);
    assert!(
        notice.detail.contains("rename") && notice.detail.contains("f3x"),
        "the unparsable chord is named: {}",
        notice.detail
    );
    assert!(
        notice.detail.contains("missing"),
        "the unknown command is named: {}",
        notice.detail
    );
    let f2: rune::Shortcut = "f2".parse().unwrap();
    assert_eq!(
        app.keybinds.chord(Action::Rename),
        Some(&f2),
        "the default stands in for the skipped chord"
    );
}

#[test]
fn a_loaded_conflict_gives_the_chord_to_the_first_declared_action() {
    let dir = fixture();
    fs::write(
        dir.path().join("keybinds.kdl"),
        "keybinds {\n    rename \"ctrl+c\"\n}\n",
    )
    .unwrap();

    let binds = saved_keybinds(&dir);
    let ctrl_c: rune::Shortcut = "ctrl+c".parse().unwrap();
    assert_eq!(
        binds.chord(Action::Rename),
        Some(&ctrl_c),
        "Rename is declared before Copy, so it keeps the chord"
    );
    assert_eq!(
        binds.chord(Action::Copy),
        None,
        "Copy's claim on its own default is dropped unbound"
    );
}

#[test]
fn ctrl_backspace_records_a_chord_instead_of_clearing() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    // Ctrl+Backspace is Trash's default; free it so Rename can take it.
    app.set_binding(Action::Trash, None).unwrap();
    app.recorders
        .get_mut(&Action::Rename)
        .expect("Rename has a recorder")
        .begin();
    let changed = app.record_key(
        Action::Rename,
        &PhysicalInput::Key {
            key: PhysicalKeyCode::Backspace,
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
            pressed: true,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        },
    );
    assert!(changed, "the recorder took the key");
    let chord: rune::Shortcut = "ctrl+backspace".parse().unwrap();
    assert_eq!(app.keybinds.chord(Action::Rename), Some(&chord));
    assert_eq!(
        saved_keybinds(&dir).chord(Action::Rename),
        Some(&chord),
        "the file has the recorded chord"
    );
}

#[test]
fn saved_settings_load_at_launch() {
    let dir = fixture();
    let path = dir.path().join("config.kdl");
    fs::write(
        &path,
        "settings {\n    show-hidden #true\n    inspector #false\n}\n",
    )
    .unwrap();

    let saved = saved_settings(&dir);
    assert!(saved.show_hidden);
    assert!(!saved.inspector);

    let mut app = App::open_with(dir.path().to_path_buf(), saved);
    app.settle_scan();
    assert!(app.show_hidden);
    assert!(!app.inspector.is_open());
    assert!(
        names(&app).contains(&".secret"),
        "the saved choice shows hidden files"
    );
}

#[test]
fn settings_and_keybinds_save_to_separate_files() {
    let dir = fixture();
    let (mut app, keybinds_path) = app_in_config_dir(&dir);
    app.toggle_hidden();
    app.toggle_setting(crate::settings::Setting::Inspector);

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("show-hidden #true"), "{config}");
    assert!(
        !config.contains("rename") && !config.contains("open-settings"),
        "keybinds stay out of the settings file: {config}"
    );
    assert!(
        !keybinds_path.exists(),
        "changing a setting doesn't write the keybinds file"
    );

    app.set_binding(Action::Rename, Some(&"f5".parse().unwrap()))
        .unwrap();
    let keybinds = fs::read_to_string(&keybinds_path).unwrap();
    assert!(
        !keybinds.contains("show-hidden") && !keybinds.contains("inspector"),
        "settings stay out of the keybinds file: {keybinds}"
    );
}

#[test]
fn a_broken_config_file_keeps_the_defaults_and_says_so() {
    let dir = fixture();
    let path = dir.path().join("config.kdl");
    fs::write(&path, "settings { show-hidden #true").unwrap();

    let store = crate::config::Store::at(dir.path().to_path_buf());
    let problem = store
        .problem(crate::config::CONFIG)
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
    let saved = Settings::from_doc(store.doc(crate::config::CONFIG));
    assert!(!saved.show_hidden);
    assert!(saved.inspector);
}

#[test]
fn recording_a_chord_in_the_settings_binds_and_saves_it() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    click(&mut rt, "record-rename-field");
    assert!(rt.find("record-rename-field").is_some());

    rt.physical_input(PhysicalInput::Key {
        key: PhysicalKeyCode::F5,
        mods: Mods::default(),
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.physical_input(PhysicalInput::Key {
        key: PhysicalKeyCode::F5,
        mods: Mods::default(),
        pressed: false,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    });
    rt.frame(0.1);

    let f5: rune::Shortcut = "f5".parse().unwrap();
    assert_eq!(rt.state.keybinds.chord(Action::Rename), Some(&f5));
    let saved = saved_keybinds(&dir);
    assert_eq!(saved.chord(Action::Rename), Some(&f5), "the file has it");
}

#[test]
fn the_recorder_shows_the_bound_chord_as_a_keycap() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");

    let first = rt.state.keybinds.keycaps(Action::Rename)[0].clone();
    let drawn = rt.elements().iter().any(|e| {
        e.path.contains("/record-rename-field/")
            && e.path.ends_with("/keycap0/cap/face/label")
            && e.text.as_deref() == Some(first.as_str())
    });
    assert!(
        drawn,
        "the rename recorder draws its chord {first:?} on a key in a tray"
    );
}

#[test]
fn the_recorder_cancels_with_escape_and_clears_with_backspace() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");

    let f2: rune::Shortcut = "f2".parse().unwrap();
    click(&mut rt, "record-rename-field");
    press(&mut rt, PhysicalKeyCode::Escape);
    assert_eq!(rt.state.keybinds.chord(Action::Rename), Some(&f2));
    assert!(!rt.state.recorders[&Action::Rename].is_recording());

    click(&mut rt, "record-rename-field");
    press(&mut rt, PhysicalKeyCode::Backspace);
    assert_eq!(rt.state.keybinds.chord(Action::Rename), None);
    assert_eq!(
        saved_keybinds(&dir).chord(Action::Rename),
        None,
        "the file has the cleared chord"
    );
}

#[test]
fn the_settings_pages_group_their_rows_into_a_card_beside_the_rail() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");

    let elements = rt.elements();
    let find = |key: &str| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is drawn"))
    };
    let rail = find("settings-sidebar").rect;
    let panel = find("settings-panel").rect;
    assert_eq!(
        (panel[0] - rail[0], panel[1] - rail[1]),
        (rail[2], 8.0),
        "the panel starts where the rail ends, inset 8 pt from the top"
    );
    let card = find("settings-browser-card");
    let toggle = find("setting-hidden");
    assert!(
        toggle.path.starts_with(&card.path),
        "the hidden-files switch sits in the Browser card"
    );
}

#[test]
fn resetting_a_keybind_takes_its_line_out_of_the_file() {
    let dir = fixture();
    let (app, path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    assert!(
        rt.find("reset-binding-rename").is_none(),
        "the built-in chord needs no reset"
    );

    click(&mut rt, "record-rename-field");
    press(&mut rt, PhysicalKeyCode::F5);
    assert!(rt.state.keybinds.is_custom(Action::Rename));
    assert!(
        rt.find("reset-binding-rename").is_some(),
        "the file names Rename now, so it can be reset"
    );

    click(&mut rt, "reset-binding-rename");
    assert_eq!(
        rt.state.keybinds.chord(Action::Rename),
        Keybinds::defaults().chord(Action::Rename),
        "resetting brings the default back"
    );
    assert!(
        rt.find("reset-binding-rename").is_none(),
        "the undo goes with the line"
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("rename"),
        "the line is out of the file: {text}"
    );
    assert!(!saved_keybinds(&dir).is_custom(Action::Rename));
}

#[test]
fn resetting_a_setting_takes_its_key_out_of_the_config() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    assert!(
        rt.find("reset-hidden").is_none(),
        "there is nothing to reset until the file names the setting"
    );

    click(&mut rt, "setting-hidden");
    click(&mut rt, "setting-inspector");
    assert!(
        rt.find("reset-hidden").is_some(),
        "the switch writes the setting into the file"
    );

    click(&mut rt, "reset-hidden");
    assert!(!rt.state.show_hidden, "resetting brings the default back");
    assert!(
        rt.find("reset-hidden").is_none(),
        "the Reset goes with the key"
    );
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(!config.contains("show-hidden"), "{config}");
    assert!(
        config.contains("inspector #false"),
        "the setting left alone stays: {config}"
    );
}

#[test]
fn the_behavior_switches_save_their_settings() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    assert!(rt.state.config.folders_first, "folders start above files");
    click(&mut rt, "setting-folders-first");
    assert!(!rt.state.config.folders_first);
    assert!(rt.state.config.confirm_trash, "trashing asks first");
    scroll_settings_into_view(&mut rt, "setting-confirm-trash");
    click(&mut rt, "setting-confirm-trash");
    assert!(!rt.state.config.confirm_trash);

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("folders-first #false"), "{config}");
    assert!(config.contains("confirm-trash #false"), "{config}");
    let saved = saved_settings(&dir);
    assert!(!saved.folders_first);
    assert!(!saved.confirm_trash);
}

#[test]
fn the_column_switches_take_a_column_out_of_the_list() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    scroll_settings_into_view(&mut rt, "setting-size-column");
    click(&mut rt, "setting-size-column");
    assert!(!rt.state.config.show_size, "the switch drops the column");
    click(&mut rt, "close-settings");
    rt.frame(0.1);

    assert!(rt.find("size").is_none(), "the Size column left the list");
    assert!(rt.find("kind").is_some(), "the other columns stayed");

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("show-size #false"), "{config}");
}

#[test]
fn the_system_icon_setting_is_off_by_default_and_saves_its_switch() {
    assert!(
        !Settings::default().system_icons,
        "the built-in glyphs start"
    );
    assert!(!Setting::SystemIcons.default_on());
    assert_eq!(Setting::SystemIcons.name(), "system-icons");
    assert_eq!(Setting::SystemIcons.id(), "system-icons");

    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    click(&mut rt, "setting-system-icons");
    assert!(
        rt.state.config.system_icons,
        "the switch asks for the theme"
    );

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("system-icons #true"), "{config}");
    assert!(saved_settings(&dir).system_icons);
}

#[test]
fn the_zebra_stripes_setting_is_on_by_default_and_toggles_stripes() {
    assert!(Settings::default().zebra_stripes, "stripes start on");
    assert!(Setting::ZebraStripes.default_on());
    assert_eq!(Setting::ZebraStripes.name(), "zebra-stripes");
    assert_eq!(Setting::ZebraStripes.id(), "zebra-stripes");

    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let first_row_id = rt.state.listing.row(0).unwrap().id.clone();
    let second_row_id = rt.state.listing.row(1).unwrap().id.clone();
    let row_fill = |rt: &rune::Runtime<App>, id: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(id))
            .map(|e| e.fill)
            .unwrap()
    };

    assert_ne!(
        row_fill(&rt, &first_row_id),
        row_fill(&rt, &second_row_id),
        "second row has a stripe fill by default"
    );

    click(&mut rt, "open-settings");
    click(&mut rt, "setting-zebra-stripes");
    assert!(
        !rt.state.config.zebra_stripes,
        "the switch turns zebra stripes off"
    );

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("zebra-stripes #false"), "{config}");
    assert!(!saved_settings(&dir).zebra_stripes);

    click(&mut rt, "close-settings");
    assert_eq!(
        row_fill(&rt, &first_row_id),
        row_fill(&rt, &second_row_id),
        "rows share the same background after turning off zebra stripes"
    );

    click(&mut rt, "open-settings");
    click(&mut rt, "reset-zebra-stripes");
    assert!(rt.state.config.zebra_stripes);
    click(&mut rt, "close-settings");
    assert_ne!(
        row_fill(&rt, &first_row_id),
        row_fill(&rt, &second_row_id),
        "stripes return after resetting the setting"
    );
}

#[test]
fn the_nautilus_extension_setting_is_off_by_default_and_saves_its_switch() {
    assert!(
        !Settings::default().nautilus_extensions,
        "before the switch is on, the menus are Sheath's own"
    );
    assert!(!Setting::Nautilus.default_on());
    assert_eq!(Setting::Nautilus.name(), "nautilus-extensions");
    assert_eq!(Setting::Nautilus.id(), "nautilus-extensions");
    assert_eq!(
        crate::nautilus::supported(),
        cfg!(target_os = "linux"),
        "only Linux has Nautilus to read extensions from"
    );
    if !crate::nautilus::supported() {
        return;
    }

    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "open-settings");
    scroll_settings_into_view(&mut rt, "setting-nautilus-extensions");
    click(&mut rt, "setting-nautilus-extensions");
    assert!(
        rt.state.config.nautilus_extensions,
        "the switch offers the extensions' items"
    );

    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("nautilus-extensions #true"), "{config}");
    assert!(saved_settings(&dir).nautilus_extensions);

    click(&mut rt, "setting-nautilus-extensions");
    assert!(!rt.state.config.nautilus_extensions);
    assert!(
        fs::read_to_string(dir.path().join("config.kdl"))
            .unwrap()
            .contains("nautilus-extensions #false"),
        "turning it off is still written, as off"
    );
}
