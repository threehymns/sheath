//! How many times one frame polls, and what lands in the frame that asked for it: the baseline
//! the follow-up poll costs today, so a frame that asks for its next poll itself — a picker
//! answer, a pane search — has numbers to be judged against when the follow-up goes away.

use super::helpers::*;
use crate::app::pick::{Mode, Pick, Request};
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::app::App;

fn settled() -> (tempfile::TempDir, Runtime<App>) {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    for _ in 0..5 {
        rt.frame(0.1);
    }
    (dir, rt)
}

/// An idle frame and a layout-only frame poll once; a frame whose keystroke a handler answers
/// polls twice, because Rune runs `poll` again after the handler so what it queued lands in
/// the same frame. Two is the cost being measured here: when the follow-up poll can be turned
/// off, this expectation falls to one and every site that relied on it asks for its own poll.
#[test]
fn a_frame_polls_once_idle_and_layout_only_and_twice_per_keystroke() {
    let (_dir, mut rt) = settled();

    let polls = rt.state.polls;
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.polls - polls, 1, "an idle frame polls once");

    rt.set_viewport((640.0, 760.0), 2.0);
    let polls = rt.state.polls;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.polls - polls,
        1,
        "a layout-only frame polls once: layout observers trigger no follow-up"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    let polls = rt.state.polls;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.polls - polls,
        2,
        "a keystroke frame polls twice: the handler's follow-up poll lands its work"
    );
}

/// Return in the picker answers it in the frame that takes the key, through the runtime: the
/// key sets the ask, the follow-up poll lands it, and `finish_pick` closes the window — all
/// before the frame commits, with no second frame driven by the test.
#[test]
fn return_closes_the_picker_in_the_frame_that_takes_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Open,
        multiple: false,
        modal: true,
        print0: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
        choices: Vec::new(),
    }));
    app.select_id("f:notes.md");
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.shell_request.is_some(),
        "Return closed the window in its own frame, not a frame later"
    );
}

/// Typing in the pane's search field runs the search and reads its rows again in the typing
/// frame: `apply_search` left the frame stale, and the poll that follows the keystroke is the
/// one that rebuilds it, so the view is never drawn from rows behind the query. Without the
/// terminal engine the search matches nothing, but the field, the change handler and the
/// stale check run the same way, so the test holds on either build.
#[test]
fn typing_in_the_pane_search_refreshes_its_frame() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.state.term.open(dir.path().to_path_buf());
    for _ in 0..100 {
        rt.frame(1.0 / 60.0);
        if !rt.state.term.frame_stale() && !rt.state.term.frame.lines.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    rt.state.term.open_search();
    rt.frame(0.1);
    click(&mut rt, "terminal-search-input");

    rt.key(KeyEvent {
        key: Key::Text("x".to_owned()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.term.search_text().text,
        "x",
        "the keystroke landed in the search field"
    );
    assert!(
        !rt.state.term.frame_stale(),
        "the search's rows were read again in the typing frame"
    );
}
