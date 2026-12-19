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
fn a_picker_disables_the_commands_that_would_change_files() {
    use crate::keybinds::Action;
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.select_id("f:file2.txt");

    for action in [
        Action::Rename,
        Action::Move,
        Action::Trash,
        Action::Delete,
        Action::Copy,
        Action::Cut,
        Action::Paste,
        Action::Duplicate,
        Action::MakeAlias,
        Action::NewFile,
    ] {
        assert!(
            !app.action_enabled(action),
            "{action:?} would change a file from inside a dialog"
        );
    }
    // Running one anyway is a no-op: the palette reaches perform without the picker's keys.
    app.run_action(Action::Duplicate, &mut Tx::default());
    assert!(
        !dir.path().join("file2 copy.txt").exists(),
        "no file was duplicated by the dialog"
    );
    assert!(
        app.action_enabled(Action::NewFolder),
        "New Folder remains the dialog's one write"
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

#[test]
fn a_picker_chooses_a_material_without_writing_the_config() {
    let dir = fixture();
    let mut app = app(&dir);
    app.store = crate::config::Store::at(dir.path().to_path_buf());
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    app.set_material(crate::material::Material::Acrylic);
    assert_eq!(app.config.material, crate::material::Material::Acrylic);
    assert!(
        !dir.path().join("config.kdl").exists(),
        "a dialog's material choice is not written to config.kdl"
    );

    app.reset_material();
    assert_eq!(app.config.material, crate::material::Material::Off);
    assert!(
        !dir.path().join("config.kdl").exists(),
        "resetting it does not create config.kdl either"
    );
}
