//! The footer's field: the selection it mirrors, the text it keeps, and the keys it takes.

use super::support::{markdown, request};
use crate::app::pick::{Ask, Mode, Pick, Request};
use crate::keybinds::Action;
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods};

#[test]
fn the_field_fills_with_the_name_of_the_row_chosen() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "the bar shows the row a click chose"
    );
    assert_eq!(rt.state.pick_answer(), [dir.path().join("notes.md")]);

    rt.state.clear_selection();
    rt.frame(0.0);
    assert!(
        rt.state.pick_name().text.is_empty(),
        "a cleared selection leaves the field empty"
    );
}

#[test]
fn a_set_of_rows_is_listed_in_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_all();
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt, file10.txt, notes.md",
        "the names the choice returns, in the list's order"
    );
    assert_eq!(
        rt.state.pick_answer().len(),
        3,
        "the three files, not the folder"
    );
}

#[test]
fn the_list_leaves_out_the_files_the_filter_does_not_answer() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_all();
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "a file the filter leaves out is no part of the answer, so it is no name here"
    );
}

#[test]
fn a_name_typed_over_the_mirror_is_kept() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:file2.txt");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt",
        "a Save starts as the row it would overwrite"
    );

    rt.state.pick_name().text = "report".to_owned();
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "report",
        "the field is the user's after a keystroke"
    );
}

#[test]
fn a_save_click_names_the_file_it_landed_on() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "report".to_owned();
    rt.frame(0.0);
    click(&mut rt, "f:notes.md");
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "a click names the row it landed on, as it does in open mode"
    );
    assert_eq!(rt.state.pick_answer(), [dir.path().join("notes.md")]);
}

#[test]
fn a_save_click_on_a_folder_keeps_the_name_it_had() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "report".to_owned();
    rt.frame(0.0);
    click(&mut rt, "f:alpha");
    assert_eq!(
        rt.state.pick_name().text,
        "report",
        "a folder has no name a save could write, so the field keeps its own"
    );
}

#[test]
fn a_folder_click_names_the_folder_it_landed_on() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    assert_eq!(rt.state.pick_name().text, "alpha");
    assert_eq!(rt.state.pick_answer(), [dir.path().join("alpha")]);
}

#[test]
fn a_swept_box_is_the_answer_after_a_typed_path() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.frame(0.0);
    drag_box(&mut rt, "f:file2.txt", Mods::default());
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt, file10.txt, notes.md",
        "a swept box names the rows it chose, as a click does"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [
            dir.path().join("file2.txt"),
            dir.path().join("file10.txt"),
            dir.path().join("notes.md")
        ],
        "Accept answers the rows the box swept, not the path typed before it"
    );
}

#[test]
fn a_folder_pick_mirrors_the_folder_chosen() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:alpha");
    rt.frame(0.0);
    assert_eq!(rt.state.pick_name().text, "alpha");
    assert_eq!(rt.state.pick_answer(), [dir.path().join("alpha")]);

    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert!(
        rt.state.pick_name().text.is_empty(),
        "a file is no folder name to mirror"
    );
}

#[test]
fn an_empty_answer_leaves_the_picker_open() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "a Save with no name accepts nothing and stays up"
    );
}

#[test]
fn entering_the_folder_the_field_names_clears_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "alpha".to_owned();
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);

    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "Return stepped into the folder the field named"
    );
    assert!(
        rt.state.pick_name().text.is_empty(),
        "the spent name is dropped, so the field mirrors the folder it opened"
    );
    assert!(
        rt.state.pick_answer().is_empty(),
        "and there is nothing left to accept in the folder it left"
    );
}

#[test]
fn the_footer_field_takes_the_keyboard_as_the_picker_opens() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        rt.state.pick_name().focused,
        "the footer field is where typing goes"
    );
    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "n",
        "a letter is the field's, not a jump in the list"
    );
}

#[test]
fn escape_cancels_while_the_footer_field_has_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Text("nope".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    // The status is process-wide, so the lock keeps another test's answer out of the read
    // below.
    let _status = super::status_lock();
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    // The key lands in the frame's input pass, so the cancel is carried out in the next poll.
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(
        crate::app::pick::exit_status(),
        Some(crate::app::pick::CANCELLED),
        "the field's Escape cancels the dialog"
    );
}

#[test]
fn down_still_walks_the_rows_from_the_focused_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.listing.focused().is_some(),
        "Down still walks the list while the field has the keyboard"
    );
}

#[test]
fn ctrl_a_in_the_name_field_selects_its_text() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Save,
        name: "report.txt".to_owned(),
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().set_selection(0, 0);
    let select_all = event_for(&rt.state, Action::SelectAll, Key::Command('a'));
    rt.key(select_all);
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().selected(),
        "report.txt",
        "the name field's own text is what Ctrl+A selects"
    );
    assert_eq!(
        rt.state.selection_len(),
        0,
        "the field, not the rows, took the key"
    );
}

#[test]
fn typing_after_a_row_click_selects_the_name_it_starts() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    assert_eq!(rt.state.pick_name().text, "file2.txt");
    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:notes.md"],
        "a letter after a click still jumps to the name it starts"
    );
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "and the field mirrors the row it chose"
    );
}

#[test]
fn a_picker_keeps_the_view_shortcuts_of_the_browser() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(!rt.state.listing.is_shown("f:.secret"));

    // With the rows in front, Ctrl+A is the list's, as it is in the browser: the files can be
    // chosen from the keyboard without a pointer, and the footer counts them.
    click(&mut rt, "f:file2.txt");
    let select_all = event_for(&rt.state, Action::SelectAll, Key::Command('a'));
    rt.key(select_all);
    rt.frame(0.1);
    assert_eq!(rt.state.selection_len(), 4, "every row is chosen");
    assert_eq!(
        rt.state.pick_answer().len(),
        3,
        "the folder is a row, not a file the dialog returns"
    );

    // Ctrl+Shift+Period shows the dotfile, so a hidden folder is reachable from the keyboard.
    let toggle = event_for(&rt.state, Action::ToggleHidden, Key::Text(".".to_owned()));
    rt.key(toggle);
    rt.frame(0.1);
    assert!(
        rt.state.listing.is_shown("f:.secret"),
        "the dotfile appears"
    );
}

#[test]
fn a_dialog_answers_no_command_that_changes_a_file() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "f:notes.md");

    // Ctrl+Backspace moves a file to the trash in the browser; in a dialog it must answer
    // nothing, because the program that asked chose nothing yet.
    let trash = event_for(&rt.state, Action::Trash, Key::Backspace);
    rt.key(trash);
    rt.frame(0.1);
    assert!(
        dir.path().join("notes.md").exists(),
        "the dialog moved the file it was only showing"
    );
    assert!(rt.state.pick.is_some(), "the dialog stays up");
}

#[test]
fn return_in_the_search_field_does_not_answer_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Save,
        name: "notes.md".to_owned(),
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "search");
    rt.key(KeyEvent {
        key: Key::Text("no".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "Return searched; it did not answer"
    );
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_none()),
        "nor did it ask to replace the name the field still holds"
    );
}

#[test]
fn escape_while_searching_clears_the_search_before_cancelling() {
    // Called on the picker's keys directly: through the runtime the search widget's own
    // handler takes Escape first, so this is the layering `pick_key` itself must keep.
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.search.focused = true;
    app.search.text = "notes".to_owned();
    app.apply_filter();
    app.settle_find();
    assert_eq!(names(&app), ["notes.md"], "the search holds the list");

    let escape = KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    };
    let mut tx = rune::Tx::default();
    assert!(
        app.pick_key(&escape, &mut tx),
        "Escape is spent on the search it focused"
    );
    assert!(app.search.text.is_empty(), "and the search is cleared");
    assert_eq!(app.listing.len(), 4, "the folder's rows are back");
    assert!(
        app.pick.as_ref().is_some_and(|pick| pick.ask.is_none()),
        "the dialog was not asked to cancel"
    );

    assert!(app.pick_key(&escape, &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.ask),
        Some(Some(Ask::Cancel)),
        "the next Escape, the search spent, cancels the dialog"
    );
}

#[test]
fn a_typed_name_that_spells_the_mirror_stays_the_users() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert_eq!(rt.state.pick_name().text, "notes.md");

    // A keystroke that spells the selected name again is still typing: the rows must not take
    // the field back when the selection changes next.
    rt.key(KeyEvent {
        key: Key::Text("notes.md".into()),
        mods: Mods::default(),
    });
    rt.frame(0.0);
    rt.state.select_id("f:file2.txt");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "the field stays the user's, even though its text spells the mirror"
    );
}

#[test]
fn return_on_a_focused_folder_enters_it_in_open_and_save() {
    for mode in [Mode::Open, Mode::Save] {
        let dir = fixture();
        let mut app = app(&dir);
        app.pick = Some(Pick::new(&request(mode, false)));
        let mut rt = runtime(app);
        rt.frame(0.0);

        click(&mut rt, "f:alpha");
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.1);
        assert_eq!(
            rt.state.cwd,
            dir.path().join("alpha"),
            "{mode:?} enters the folder the keyboard moved to"
        );
        assert!(rt.state.pick.is_some(), "{mode:?} stays open");
    }
}

#[test]
fn a_save_accept_is_live_while_a_folder_is_focused_to_enter() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    rt.frame(0.1);
    assert!(
        rt.state.pick_answer().is_empty(),
        "a folder is no answer a Save can give, only a place to step into"
    );
    assert!(
        rt.state.pick_would_enter(),
        "Return would step into the focused folder, so Accept must be live too"
    );
    let tree = rt.accessibility_tree();
    let accept = tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some("pick-accept")).then_some(node))
        .expect("the Accept button is drawn");
    assert!(!accept.is_disabled(), "and it is drawn enabled");
}

#[test]
fn the_filter_sheet_walks_by_page_and_backwards_tab() {
    let dir = fixture();
    let mut app = app(&dir);
    let filters: Vec<_> = (0..7)
        .map(|at| crate::app::pick::Filter::new(format!("Filter {at}"), vec!["*".to_owned()]))
        .collect();
    app.pick = Some(Pick::new(&Request {
        filters,
        ..request(Mode::Open, false)
    }));
    let mut tx = rune::Tx::default();
    let key = |key: Key, mods: Mods| KeyEvent { key, mods };
    let plain = Mods::default();
    let shifted = Mods {
        shift: true,
        ..Mods::default()
    };

    app.pick.as_mut().expect("a picker").menu = true;
    app.pick.as_mut().expect("a picker").menu_at = 6;
    assert!(app.pick_menu_key(&key(Key::PageDown, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.menu_at),
        Some(7),
        "PageDown walks five, clamped to the catch-all past the filters"
    );
    assert!(app.pick_menu_key(&key(Key::PageUp, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.menu_at),
        Some(2),
        "PageUp walks five back"
    );
    assert!(app.pick_menu_key(&key(Key::Tab, shifted), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.menu_at),
        Some(1),
        "Shift+Tab walks back one, as in the completion panel"
    );
    assert!(app.pick_menu_key(&key(Key::End, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.menu_at),
        Some(7),
        "End is the last"
    );
    assert!(app.pick_menu_key(&key(Key::Home, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.menu_at),
        Some(0),
        "Home is the first"
    );
}

#[test]
fn the_choice_sheet_walks_by_page_and_backwards_tab() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut choice = super::support::encoding();
    choice.values = (0..8)
        .map(|at| (format!("v{at}"), format!("Value {at}")))
        .collect();
    choice.selected = "v0".to_owned();
    app.pick = Some(Pick::new(&Request {
        choices: vec![choice],
        ..request(Mode::Open, false)
    }));
    let mut tx = rune::Tx::default();
    let key = |key: Key, mods: Mods| KeyEvent { key, mods };
    let plain = Mods::default();
    let shifted = Mods {
        shift: true,
        ..Mods::default()
    };

    let pick = app.pick.as_mut().expect("a picker");
    pick.choice_menu = Some(0);
    pick.choice_at = 1;
    assert!(app.pick_choice_key(&key(Key::Tab, shifted), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.choice_at),
        Some(0),
        "Shift+Tab walks back one"
    );
    assert!(app.pick_choice_key(&key(Key::PageDown, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.choice_at),
        Some(5),
        "PageDown walks five"
    );
    assert!(app.pick_choice_key(&key(Key::PageUp, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.choice_at),
        Some(0),
        "PageUp walks five back, clamped at the first"
    );
    assert!(app.pick_choice_key(&key(Key::End, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.choice_at),
        Some(7),
        "End is the last value"
    );
    assert!(app.pick_choice_key(&key(Key::Home, plain), &mut tx));
    assert_eq!(
        app.pick.as_ref().map(|pick| pick.choice_at),
        Some(0),
        "Home is the first value"
    );
}

#[test]
fn a_folder_picker_does_not_answer_a_file_activation() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:notes.md");
    rt.state.activate_id("f:notes.md", &mut rune::Tx::default());
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "a file is not the folder the dialog answers"
    );

    rt.state.activate_id("f:alpha", &mut rune::Tx::default());
    rt.frame(0.1);
    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "a folder still opens"
    );
}
