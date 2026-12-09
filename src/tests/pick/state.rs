//! A picker changes almost nothing: its one write is the folder New Folder makes, and the
//! settings its toolbar toggles, the places its sidebar offers and the files it does not create
//! all stop at the dialog.

use super::support::request;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;
use rune::Tx;

#[test]
fn a_picker_makes_a_folder_but_no_file() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut tx = Tx::default();

    app.new_folder(&mut tx);
    app.new_file(&mut tx);
    app.settle_scan();
    assert!(
        dir.path().join("New Folder").is_dir(),
        "New Folder is the one write a dialog allows"
    );
    assert!(
        !dir.path().join("New File.txt").exists(),
        "a dialog creates no file"
    );
}

#[test]
fn a_picker_adds_no_place_to_the_sidebar() {
    let dir = fixture();
    let mut app = app(&dir);
    let places = dir.path().join("places.kdl");
    app.places = crate::places::Places::at(places.clone());
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    app.add_current_place();
    assert!(
        !places.exists(),
        "the places of the session behind the dialog are not rewritten"
    );
}

#[test]
fn a_picker_offers_no_new_folder_in_an_empty_folder() {
    let empty = tempfile::tempdir().unwrap();
    let mut app = app(&empty);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        rt.find("empty-new-folder").is_none(),
        "the footer carries New Folder, so the browser's empty-folder button stays out"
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
