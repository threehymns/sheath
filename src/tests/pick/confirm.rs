//! The Save dialog's replace question: when it is asked, when it is forgotten, and the keys
//! that answer or dismiss it.

use super::support::request;
use crate::app::App;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime};
use std::fs;

fn type_text(rt: &mut Runtime<App>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
}

#[test]
fn a_plain_return_asks_the_replace_question_and_takes_the_panel_with_it() {
    let dir = fixture();
    // A file named `note` is the answer, and `notes.md` is a completion of it.
    fs::write(dir.path().join("note"), "x").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "note");
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the panel is up over the footer"
    );
    assert!(rt.presented("pick-suggest-content").is_some());

    // No row is chosen, so Return reaches the dialog, which asks about the file that is there.
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    // The accept lands in the poll, so the frame that draws the question follows it.
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.as_deref() == Some(dir.path().join("note").as_path())),
        "the dialog asked before it answers"
    );
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the question takes the line the panel floated over, so the panel is gone"
    );
    // The panel fades out rather than vanishing, so let its exit finish before looking for it.
    rt.frame(0.3);
    rt.frame(0.3);
    assert!(
        rt.presented("pick-suggest-content").is_none(),
        "and nothing is drawn over the question"
    );
    assert!(rt.presented("pick-confirm").is_some(), "the footer asks");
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
