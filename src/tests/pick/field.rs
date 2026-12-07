//! The footer's field: the selection it mirrors, the text it keeps, and the keys it takes.

use super::support::{markdown, request};
use crate::app::pick::{Mode, Pick, Request};
use crate::keybinds::Action;
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};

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
fn a_save_over_a_file_already_there_asks_before_it_answers() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.frame(0.0);
    let existing = dir.path().join("notes.md");
    assert_eq!(
        rt.state.save_confirmation(&rt.state.pick_answer()),
        Some(existing.clone()),
        "a file that is there is the one Accept has to ask about"
    );

    click(&mut rt, "pick-accept");
    // A press is handled in the frame's input pass, so the accept lands in the next poll.
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.as_deref() == Some(existing.as_path())),
        "the first Accept only names the file"
    );
    assert!(
        rt.state.pick.is_some(),
        "the dialog stays up until the question is answered"
    );
    assert!(rt.presented("pick-confirm").is_some(), "the footer asks");
}

#[test]
fn another_name_takes_the_replace_question_back() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.frame(0.0);
    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some())
    );

    rt.state.pick_name().text = "report.md".to_owned();
    rt.invalidate();
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("report.md")],
        "the field names another file now"
    );
    assert!(
        rt.state.pick_replacing().is_none(),
        "the answer the question was about is gone, so the question is no longer asked"
    );
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_none()),
        "the question is forgotten, not left to answer a later name"
    );
    assert!(
        rt.state
            .save_confirmation(&rt.state.pick_answer())
            .is_none(),
        "a name that is not there asks nothing"
    );

    // Back on the same name, the question is asked again: the file is only replaced because
    // the user answered for it, not because they once did.
    rt.state.pick_name().text = "notes.md".to_owned();
    rt.state.pick_name().mark_edited();
    rt.invalidate();
    rt.frame(0.1);
    assert_eq!(
        rt.state.save_confirmation(&rt.state.pick_answer()),
        Some(dir.path().join("notes.md")),
        "the same name asks again"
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
fn a_held_return_does_not_answer_the_replace_question() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.invalidate();
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some()),
        "the first Return asks about the file that is there"
    );

    // The held key's next repeat reaches the editor's submit; it must not be the answer.
    rt.physical_input(PhysicalInput::Key {
        key: PhysicalKeyCode::Enter,
        mods: Mods::default(),
        pressed: true,
        repeat: true,
        text: None,
        consumed_mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.pick.is_some(), "the dialog is still up");
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some()),
        "the repeat did not replace the file"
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
fn escape_closes_the_replace_question_before_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.invalidate();
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some()),
        "the first Return asks about the file that is there"
    );

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "Escape backs out of the question, not the dialog"
    );
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_none()),
        "the question is gone"
    );

    // With the pointer on the footer's button, the dialog's own key handler answers instead.
    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some()),
        "the button asks again"
    );
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "Escape still backs out of the question"
    );
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_none())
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
