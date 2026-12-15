//! The footer's two buttons driven headlessly: Cancel ends the dialog as a cancellation,
//! and Open's Accept hands over the chosen path. (The window-close path is not covered
//! here: see the note at the end of this file.)

use super::support::request;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;
use rune::Shell;

#[test]
fn clicking_the_cancel_button_cancels_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:notes.md");
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("notes.md")],
        "a file is chosen before the button is pressed"
    );

    // The status is process-wide, so the lock keeps another test's answer out of the reads.
    let _status = super::status_lock();
    click(&mut rt, "pick-cancel");
    rt.frame(0.1);
    assert_eq!(
        crate::app::pick::exit_status(),
        Some(crate::app::pick::CANCELLED),
        "the Cancel button cancels, like the field's Escape"
    );
    assert_eq!(
        rt.take_shell_request(),
        Some(Shell::Close),
        "and asks the window to close"
    );
}

#[test]
fn accepting_an_open_choice_answers_with_the_chosen_path() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "f:notes.md");
    // Accept prints exactly what pick_answer measures, so this is the path it hands over;
    // the harness captures no stdout to read it back from.
    assert_eq!(rt.state.pick_answer(), [dir.path().join("notes.md")]);

    let _status = super::status_lock();
    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert_eq!(
        crate::app::pick::exit_status(),
        Some(crate::app::pick::CHOSE),
        "Accept records a choice"
    );
    assert_eq!(
        rt.take_shell_request(),
        Some(Shell::Close),
        "and asks the window to close"
    );
}

// Window close (`crate::app::on_close` -> `pick_closed`) is left to the running app: the
// harness builds its runtime with `Runtime::with_text`, which carries no `on_close` hook
// for `request_close` to run, and the cancelled status `pick_closed` records is claimed
// by compare-exchange against a process-wide status other tests have already set, so a
// headless assertion on it would pass or fail by test order rather than by the code.
