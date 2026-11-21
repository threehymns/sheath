//! The picker window's chrome: the field's size, the filter sheet, and the pane a picker hides.

use super::support::{documents, markdown, request};
use crate::app::pick::{Mode, Pick, Request};
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods};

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
