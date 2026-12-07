//! A picker changes nothing: the folder it shows, the settings its toolbar toggles and the
//! places its sidebar offers all stop at the dialog.

use super::support::request;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;
use rune::Tx;

#[test]
fn a_picker_makes_no_folder_and_no_file() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut tx = Tx::default();

    app.new_folder(&mut tx);
    app.new_file(&mut tx);
    app.settle_scan();
    assert!(
        !dir.path().join("New Folder").exists(),
        "a dialog creates no folder"
    );
    assert!(
        !dir.path().join("New File.txt").exists(),
        "a dialog creates no file"
    );
}

#[test]
fn a_picker_toggles_its_own_view_without_writing_the_config() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let before = app.config.inspector;

    app.toggle_setting(crate::settings::Setting::Inspector);
    assert!(
        app.config.inspector != before,
        "the dialog's own inspector still opens and closes"
    );
    assert!(
        app.store.write_error.is_none(),
        "and the config file is not written from a dialog"
    );
}
