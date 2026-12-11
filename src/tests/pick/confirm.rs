//! The Save dialog's replace question: when it is asked, when it is forgotten, and the keys
//! that answer or dismiss it.

use super::support::request;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};
use std::fs;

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
fn a_plain_return_over_the_completion_panel_asks_the_replace_question() {
    let dir = fixture();
    // A name beside the file being saved keeps the panel open over a name that is there, so the
    // Return that answers the dialog is a Return the panel also sees.
    fs::write(dir.path().join("notes.md.bak"), "old").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Text("notes.md".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the panel is up beside the name that is being saved"
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    // A key is handled in the frame's input pass, so the accept lands in the next poll.
    rt.frame(0.1);
    assert!(
        rt.state.pick.as_ref().is_some_and(
            |pick| pick.confirm.as_deref() == Some(dir.path().join("notes.md").as_path())
        ),
        "the panel did not swallow Return: the dialog asks about the file that is there"
    );
}

#[test]
fn the_replace_question_takes_the_completion_panel_away() {
    let dir = fixture();
    fs::write(dir.path().join("notes.md.bak"), "old").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Text("notes.md".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.presented("pick-suggest-content").is_some(),
        "the panel is on screen while the name is typed"
    );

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
        "the dialog asks its question"
    );
    // The question is set in the poll, so the frame that draws it is the next one; the panel's
    // own closing frames come after that.
    for _ in 0..6 {
        rt.frame(0.1);
    }
    assert!(
        rt.presented("pick-confirm").is_some(),
        "the question has the line where the panel floated"
    );
    assert!(
        rt.presented("pick-suggest-content").is_none(),
        "and the completion panel is gone"
    );
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the panel is closed, not merely undrawn"
    );
}
