use super::helpers::*;
use crate::app::{SettingsTab, SheetKind};
use crate::keybinds::Action;
use rune::{Key, KeyEvent, Mods};

#[test]
fn commands_that_ask_for_input_say_so_with_an_ellipsis() {
    // The house rule (keybinds.rs): "…" when the command needs more input before it can act,
    // none when it acts at once or merely opens a view.
    for action in [Action::Rename, Action::Move, Action::GoToFolder] {
        assert!(
            action.label().ends_with('…'),
            "{} asks for input afterwards: {}",
            action.id(),
            action.label()
        );
    }
    for action in [
        Action::Copy,
        Action::Duplicate,
        Action::Paste,
        Action::MakeAlias,
        Action::NewFolder,
        Action::Trash,
        Action::Delete,
        Action::OpenSettings,
        Action::ShowEntry,
    ] {
        assert!(
            !action.label().ends_with('…'),
            "{} acts at once (or only confirms, settings permitting): {}",
            action.id(),
            action.label()
        );
    }
}

#[test]
fn the_trash_command_names_what_it_does_on_this_platform() {
    // A browser tab has no system Trash: trashing there deletes for good, so the palette —
    // which reads `label()` — must say Delete Permanently there instead of promising a
    // Trash, as the trash sheet and the row menu already do. On desktop the label is
    // unchanged. The wasm branch is type-checked by `cargo check --target wasm32-unknown-unknown`
    // (it cannot run under the desktop test harness).
    #[cfg(target_arch = "wasm32")]
    assert_eq!(Action::Trash.label(), "Delete Permanently");
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(Action::Trash.label(), "Move to Trash");
    // The id is stable either way, so searching the palette for "trash" still finds it on web.
    assert!(
        actions::matching::<Action>("trash").contains(&Action::Trash),
        "the palette search finds Trash by its id"
    );
}

#[test]
fn ctrl_p_and_ctrl_shift_p_open_the_command_bar() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let open = command_bar_event(&rt.state, false);
    rt.key(open.clone());
    rt.frame(0.1);
    assert!(rt.state.palette.is_some(), "Ctrl+P opens it");
    assert!(rt.find("command-bar").is_some());
    assert!(
        rt.find("command-rename").is_some(),
        "the registry is listed"
    );

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.palette.is_none(), "Escape closes it");

    rt.key(command_bar_event(&rt.state, true));
    rt.frame(0.1);
    assert!(rt.state.palette.is_some(), "Ctrl+Shift+P opens it too");

    rt.key(open);
    rt.frame(0.1);
    assert!(rt.state.palette.is_none(), "its chord closes it again");
}

#[test]
fn the_command_bar_keeps_the_commands_the_row_menu_no_longer_offers() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    let actions = rt.state.palette_actions();
    for action in [
        Action::MakeAlias,
        Action::SaveLayoutRule,
        Action::ShowEntry,
        Action::HideEntry,
        Action::PickRule,
        Action::ViewFolderRules,
        Action::ViewEntryRules,
    ] {
        assert!(
            actions.contains(&action),
            "{action:?} stays in the command bar"
        );
    }
}

#[test]
fn the_command_bar_filters_and_runs_a_command() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");

    rt.key(command_bar_event(&rt.state, false));
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Text("rena".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);

    assert!(rt.find("command-rename").is_some());
    assert!(
        rt.find("command-refresh").is_none(),
        "the query filters the other commands out"
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.palette.is_none());
    assert_eq!(
        rt.state.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename),
        "Return ran the filtered command"
    );
}

#[test]
fn the_command_bar_runs_a_command_picked_with_the_pointer() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(command_bar_event(&rt.state, false));
    rt.frame(0.1);
    click(&mut rt, "command-new-folder");

    assert!(rt.state.palette.is_none(), "picking one closes the bar");
    assert!(dir.path().join("New Folder").is_dir());
}

#[test]
fn the_command_bar_moves_the_selection_with_the_arrows() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(command_bar_event(&rt.state, false));
    rt.frame(0.1);
    assert_eq!(rt.state.palette.as_ref().map(|p| p.selected), Some(0));

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.palette.as_ref().map(|p| p.selected), Some(1));
    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    });
    rt.frame(0.1);

    let (x, y) = rt
        .find("command-open-settings")
        .expect("Settings is listed");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
}

#[test]
fn the_command_bar_leaves_commands_that_need_a_selection_alone() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(command_bar_event(&rt.state, false));
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Text("trash".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);

    assert!(rt.state.sheet.is_none(), "nothing is selected to trash");
    assert!(
        rt.state.palette.is_some(),
        "Enter on a disabled row leaves the bar open, as a click on it does"
    );
}

#[test]
fn the_command_bar_rows_keep_their_padding_from_the_edges() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let ([bar_x, _, bar_w, _], _) = rt.presented("command-bar").expect("the bar is drawn");
    let (row_x, row_w) = {
        let ([x, _, w, _], _) = rt
            .presented("command-rename")
            .expect("a command row is drawn");
        (x, w)
    };
    assert!(row_x >= bar_x + 5.0, "the row starts inside the bar");
    assert!(
        row_x + row_w <= bar_x + bar_w - 5.0,
        "and stops short of the far edge instead of clipping"
    );
}

#[test]
fn the_arrows_scroll_the_bar_and_keep_rows_around_the_highlight() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let actions = rt.state.palette_actions();
    let down = KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    };
    for _ in 0..10 {
        rt.key(down.clone());
        rt.frame(0.1);
    }
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }

    let selected = rt.state.palette.as_ref().expect("the bar is open").selected;
    assert_eq!(selected, 10, "the presses moved the highlight with it");
    let row = rt
        .presented(&format!("command-{}", actions[selected].id()))
        .expect("the highlighted row is drawn")
        .0;
    let viewport = rt.presented("command-scroll").expect("the list is drawn").0;
    let bottom = viewport[1] + viewport[3];
    assert!(
        row[1] >= viewport[1] - 0.5 && row[1] + row[3] <= bottom + 0.5,
        "the highlight is inside the list: {row:?} in {viewport:?}"
    );
    assert!(
        bottom - (row[1] + row[3]) >= 2.0 * 33.0,
        "and a few rows stay below it: {row:?} in {viewport:?}"
    );
}

#[test]
fn a_new_query_takes_the_bar_back_to_its_first_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let down = KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    };
    for _ in 0..10 {
        rt.key(down.clone());
        rt.frame(0.1);
    }
    let viewport = rt.presented("command-scroll").expect("the list is drawn").0;
    let first = format!("command-{}", rt.state.palette_actions()[0].id());
    assert!(
        rt.presented(&first)
            .is_none_or(|(row, _)| row[1] < viewport[1]),
        "the keys have scrolled the list past its first row"
    );

    rt.key(KeyEvent {
        key: Key::Text("e".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }

    let actions = rt.state.palette_actions();
    assert!(
        actions.len() > 12,
        "the filtered list is still taller than the bar: {}",
        actions.len()
    );
    assert_eq!(
        rt.state.palette.as_ref().expect("the bar is open").selected,
        0,
        "the first match is highlighted again"
    );
    let row = rt
        .presented(&format!("command-{}", actions[0].id()))
        .expect("the first row is drawn")
        .0;
    assert!(
        row[1] >= viewport[1] - 0.5,
        "and back in view at the top of the list: {row:?} in {viewport:?}"
    );
}

#[test]
fn the_command_bar_keys_follow_the_highlighted_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let actions = rt.state.palette_actions();
    let selected = rt.state.palette.as_ref().expect("the bar is open").selected;
    let well = |action: Action| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(&format!("keys-{}", action.id())))
            .map(|e| e.fill)
    };
    let lit = well(actions[selected]).expect("the selected row has a tray");
    let dim = actions
        .iter()
        .copied()
        .enumerate()
        .filter(|(index, _)| *index != selected)
        .find_map(|(_, action)| well(action))
        .expect("another row has a tray");
    assert_ne!(lit, dim, "the well is mixed with the row it sits on");
}

#[test]
fn the_command_bar_draws_shortcuts_as_keycaps() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let first = rt.state.keybinds.keycaps(Action::Rename)[0].clone();
    let drawn = rt.elements().iter().any(|e| {
        e.path.contains("/command-rename/")
            && e.path.ends_with("/keycap0/cap/face/label")
            && e.text.as_deref() == Some(first.as_str())
    });
    assert!(
        drawn,
        "the rename row draws its chord {first:?} on a key in a tray"
    );
}

#[test]
fn the_command_bar_reaches_the_toolbars_switches() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    // The list is longer than the bar, so each command is filtered to before it is picked.
    let run = |rt: &mut rune::Runtime<crate::app::App>, query: &str, key: &str| {
        rt.key(command_bar_event(&rt.state, false));
        rt.frame(0.1);
        for ch in query.chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
            rt.frame(0.05);
        }
        assert!(rt.find(key).is_some(), "{key} is listed for {query:?}");
        click(rt, key);
    };

    run(&mut rt, "layout", "command-toggle-layout");
    assert!(rt.state.is_grid(), "the command flips the layout");

    run(&mut rt, "inspector", "command-toggle-inspector");
    assert!(!rt.state.inspector.is_open(), "the inspector closes");

    run(&mut rt, "folders", "command-toggle-folders-first");
    assert!(!rt.state.config.folders_first);
}

#[test]
fn a_picker_palette_offers_no_go_to_folder_sheet() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        !rt.state.action_enabled(Action::GoToFolder),
        "Go to Folder is out of a dialog's commands, however it is reached"
    );
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);
    // The rows are virtual: only the mounted window is on screen, so arrow down to the
    // Go to Folder row first (scroll_into_view mounts it) and let the scroll settle.
    let go_to = rt
        .state
        .palette_actions()
        .iter()
        .position(|action| *action == Action::GoToFolder)
        .expect("the palette offers Go to Folder");
    let down = KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    };
    for _ in 0..go_to {
        rt.key(down.clone());
        rt.frame(0.1);
    }
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    click(&mut rt, "command-go-to-folder");
    assert!(
        rt.state.sheet.is_none(),
        "picking it in the palette opens no Navigate sheet over the dialog"
    );

    // The sidebar's Settings button is no side door either: disabled in a picker, so a
    // press there changes nothing.
    rt.state.close_palette();
    rt.invalidate();
    rt.frame(0.1);
    click(&mut rt, "open-settings");
    assert!(
        rt.state.settings.is_none(),
        "the settings button stays shut inside a dialog"
    );
}

#[test]
fn resetting_a_binding_whose_default_another_action_holds_says_so() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    // Rename moves off F2 and Move takes F2, so Rename's default is held by another
    // action and resetting Rename must refuse rather than steal it back.
    rt.state
        .set_binding(Action::Rename, Some(&"ctrl+shift+r".parse().unwrap()))
        .expect("the new chord is free");
    let rename_default = actions::default_shortcut(Action::Rename).expect("Rename is bound");
    rt.state
        .set_binding(Action::Move, Some(&rename_default))
        .expect("F2 is free once Rename moved");

    rt.state.reset_binding(Action::Rename);
    assert!(
        rt.state.keybinds.is_custom(Action::Rename),
        "the reset refused: the chord stays the custom one"
    );
    assert!(
        matches!(
            rt.state.recorders[&Action::Rename].error(),
            Some(rune::ShortcutError::Conflict)
        ),
        "and the recorder carries the conflict for the field to show"
    );
}
