use super::helpers::*;
use crate::app::{App, Layout, Sheet, SheetKind};
use crate::drives::{Drive, DriveKind, Drives};
use crate::places::Places;
use crate::rules::Resolved;
use crate::views::Views;
use rune::{Key, KeyEvent, Mods, Runtime, TextEdit};
use std::fs;
use std::path::PathBuf;

fn mounted_drive(name: &str, mountpoint: PathBuf) -> Drive {
    Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint: Some(mountpoint),
        kind: DriveKind::Storage,
    }
}

fn unmounted_drive(name: &str) -> Drive {
    Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint: None,
        kind: DriveKind::Storage,
    }
}

/// Whether the menu item keyed `key` reads as disabled in the accessible tree.
fn menu_item_disabled(rt: &Runtime<App>, key: &str) -> bool {
    let tree = rt.accessibility_tree();
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node.is_disabled()))
        .unwrap_or_else(|| panic!("no menu item keyed {key:?}"))
}

/// A places file holding one volume place whose stored path is long gone.
fn stale_volume_places(state: &tempfile::TempDir) -> PathBuf {
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n}\n",
    )
    .unwrap();
    file
}

#[test]
fn right_clicking_a_place_offers_a_menu_and_removing_hides_its_row() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let second = dir.path().join("second");
    fs::create_dir(&second).unwrap();
    let alpha = dir.path().join("alpha");
    let alpha_id = format!("folder:{}", alpha.display());
    let second_id = format!("folder:{}", second.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[
            (alpha_id.clone(), alpha.display().to_string()),
            (second_id.clone(), second.display().to_string()),
        ],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let key = format!("place-{alpha_id}");
    right_click(&mut rt, &key);
    assert!(rt.state.place_menu.is_some(), "the place menu opens");
    assert!(
        rt.find("place-menu-item0").is_some(),
        "Show in Folder is offered"
    );
    let labels: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("place-menu"))
        .filter_map(|e| e.text)
        .collect();
    assert!(
        !labels
            .iter()
            .any(|label| label.starts_with("Open") || label.starts_with("Mount")),
        "no Open or Mount stands in the place menu: {labels:?}"
    );
    assert!(rt.find("place-menu-item2").is_some(), "Rename is offered");
    assert!(
        rt.find("place-menu-item3").is_some(),
        "Rename on Disk is offered"
    );
    assert!(rt.find("place-menu-item4").is_some(), "Remove is offered");

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.place_menu.is_none(), "Escape closes the menu");
    assert!(rt.find(&key).is_some(), "and leaves the place alone");

    right_click(&mut rt, &key);
    click(&mut rt, "place-menu-item4");
    rt.frame(0.1);

    assert!(
        rt.state.place_menu.is_none(),
        "picking an item closes the menu"
    );
    assert!(rt.find(&key).is_none(), "the row leaves the sidebar");
    assert!(
        rt.state
            .places
            .get(&alpha_id)
            .is_some_and(|place| place.hidden),
        "the place is kept in the file, hidden"
    );
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("hidden=#true"),
        "the file marks it hidden: {text}"
    );
    assert!(
        rt.find(&format!("place-{second_id}")).is_some(),
        "the other place stays"
    );
}

#[test]
fn the_place_menu_renames_the_display_name_in_place() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[(alpha_id.clone(), alpha.display().to_string())],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let key = format!("place-{alpha_id}");
    right_click(&mut rt, &key);
    click(&mut rt, "place-menu-item2");
    rt.frame(0.1);

    assert!(rt.state.place_menu.is_none(), "the menu closes");
    let rename = rt
        .state
        .place_rename
        .as_ref()
        .expect("the row shows a field");
    assert_eq!(rename.edit.text, "alpha", "the field starts on the name");

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.place_rename.is_none(), "Escape ends the edit");
    assert_eq!(
        rt.state.places.get(&alpha_id).unwrap().name,
        "alpha",
        "and changes nothing"
    );

    right_click(&mut rt, &key);
    click(&mut rt, "place-menu-item2");
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Text("Projects".into()),
        mods: Mods::default(),
    });
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);

    assert!(rt.state.place_rename.is_none(), "Return ends the edit");
    assert_eq!(
        rt.state.places.get(&alpha_id).unwrap().name,
        "Projects",
        "the sidebar shows the new name"
    );
    assert!(alpha.is_dir(), "the folder keeps its own name on disk");
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("name=Projects"),
        "the file keeps the display name: {text}"
    );
}

#[test]
fn the_place_menu_renames_the_folder_on_disk_and_follows_it() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[(alpha_id.clone(), alpha.display().to_string())],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    app.views = Views::at(state.path().join("views.kdl"));
    app.views.set(
        &alpha,
        Resolved {
            layout: Some(Layout::Grid),
            ..Resolved::default()
        },
    );
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.navigate(alpha.clone());
    rt.frame(0.1);
    assert_eq!(rt.state.cwd.as_path(), alpha.as_path());

    right_click(&mut rt, &format!("place-{alpha_id}"));
    click(&mut rt, "place-menu-item3");
    rt.frame(0.1);

    assert_eq!(
        rt.state.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::RenamePlace)
    );
    assert!(rt.find("rename-place-dialog").is_some());
    rt.key(KeyEvent {
        key: Key::Text("renamed".into()),
        mods: Mods::default(),
    });
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);

    let renamed = dir.path().join("renamed");
    assert!(rt.state.sheet.is_none(), "the sheet closes");
    assert!(!alpha.exists(), "the folder left its old name behind");
    assert!(renamed.is_dir(), "the folder has its new name on disk");
    assert_eq!(
        rt.state.cwd.as_path(),
        renamed.as_path(),
        "the open folder follows the rename"
    );

    let new_id = format!("folder:{}", renamed.display());
    let place = rt
        .state
        .places
        .get(&new_id)
        .expect("the place moved to the new path");
    assert_eq!(place.path, renamed);
    assert_eq!(place.name, "renamed", "a derived name follows the folder");
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&crate::rules::quote(&new_id)),
        "the file holds the new path: {text}"
    );
    assert_eq!(
        Views::at(state.path().join("views.kdl"))
            .get(&renamed)
            .layout,
        Some(Layout::Grid),
        "what the folder was showing follows the rename"
    );
}

#[test]
fn the_place_menu_shows_a_place_in_its_folder() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let second = dir.path().join("second");
    fs::create_dir(&second).unwrap();
    let alpha = dir.path().join("alpha");
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[(alpha_id.clone(), alpha.display().to_string())],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.navigate(second.clone());
    rt.frame(0.1);
    assert_eq!(rt.state.cwd.as_path(), second.as_path());

    right_click(&mut rt, &format!("place-{alpha_id}"));
    click(&mut rt, "place-menu-item0");
    rt.frame(0.1);
    rt.frame(0.1);

    assert_eq!(
        rt.state.cwd.as_path(),
        dir.path(),
        "the folder holding the place is open"
    );
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:alpha"),
        "the place is selected there"
    );
}

#[test]
fn right_clicking_a_mounted_drive_offers_show_eject_and_a_terminal() {
    let dir = fixture();
    let alpha = dir.path().join("alpha");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted_drive("stick", alpha)]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, "drive-volume:stick");
    assert!(rt.state.drive_menu.is_some(), "the drive menu opens");
    assert!(
        rt.find("drive-menu-item0").is_some(),
        "Show in Folder is offered"
    );
    let labels: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("drive-menu"))
        .filter_map(|e| e.text)
        .collect();
    assert!(
        !labels.iter().any(|label| label.starts_with("Open “")
            || label.starts_with("Mount “")
            || label == "Open"),
        "no Open or Mount heads the drive menu: {labels:?}"
    );
    assert!(rt.find("drive-menu-item2").is_some(), "Eject is offered");
    assert!(
        rt.find("drive-menu-item3").is_some(),
        "Open Terminal Here is offered"
    );
    assert!(
        !menu_item_disabled(&rt, "drive-menu-item2"),
        "a mounted drive's Eject is enabled"
    );
    assert!(
        !menu_item_disabled(&rt, "drive-menu-item3"),
        "and its terminal is enabled"
    );

    click(&mut rt, "drive-menu-item3");
    assert!(rt.state.drive_menu.is_none(), "picking an item closes it");
    assert!(
        rt.state.term.is_open(),
        "the terminal pane opens at the drive"
    );
}

#[test]
fn a_drive_menu_closes_when_its_drive_loses_its_mountpoint() {
    let dir = fixture();
    let alpha = dir.path().join("alpha");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted_drive("stick", alpha)]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, "drive-volume:stick");
    assert!(rt.state.drive_menu.is_some(), "the drive menu opens");
    assert!(
        rt.find("drive-menu-item2").is_some(),
        "Eject is offered while the drive is mounted"
    );
    assert!(
        rt.find("drive-menu-item3").is_some(),
        "Open Terminal Here is offered while the drive is mounted"
    );

    // The probe now finds the drive unmounted: Eject and Open Terminal Here no longer have a
    // mountpoint to act on, so the menu closes instead of keeping them up.
    rt.state.drives = Drives::fixed(vec![unmounted_drive("stick")]);
    rt.frame(0.1);
    assert!(
        rt.state.drive_menu.is_none(),
        "the drive menu closes when the drive loses its mountpoint"
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.path.contains("drive-menu") && !e.exiting),
        "and no stale drive menu is drawn"
    );

    // Remounted at another folder: the drive is still mounted, so its menu stays open with
    // both actions available.
    rt.state.drives = Drives::fixed(vec![mounted_drive("stick", dir.path().join("second"))]);
    right_click(&mut rt, "drive-volume:stick");
    assert!(rt.state.drive_menu.is_some(), "the drive menu reopens");
    rt.state.drives = Drives::fixed(vec![mounted_drive("stick", dir.path().join("alpha"))]);
    rt.frame(0.1);
    assert!(
        rt.state.drive_menu.is_some(),
        "a mounted drive keeps its menu when its mountpoint moves"
    );
    assert!(
        !menu_item_disabled(&rt, "drive-menu-item2"),
        "a mounted drive's Eject stays enabled"
    );
    assert!(
        !menu_item_disabled(&rt, "drive-menu-item3"),
        "a mounted drive's terminal stays enabled"
    );

    // The drive disappears from the list altogether: its menu closes too.
    rt.state.drives = Drives::fixed(Vec::new());
    rt.frame(0.1);
    assert!(
        rt.state.drive_menu.is_none(),
        "the drive menu closes when the drive is gone"
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.path.contains("drive-menu") && !e.exiting),
        "and no stale drive menu is drawn after the drive is gone"
    );
}

#[test]
fn right_clicking_an_unmounted_drive_opens_no_menu() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![unmounted_drive("stick")]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, "drive-volume:stick");
    assert!(
        rt.state.drive_menu.is_none(),
        "an unmounted drive gets no menu: pressing its row mounts it"
    );
    assert!(
        !rt.elements().iter().any(|e| e.path.contains("drive-menu")),
        "and no drive menu is drawn"
    );
}

#[test]
fn a_pickers_drive_row_opens_no_menu() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted_drive("stick", dir.path().join("alpha"))]);
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, "drive-volume:stick");
    assert!(
        rt.state.drive_menu.is_none(),
        "a picker offers no drive menu"
    );
    assert!(
        !rt.elements().iter().any(|e| e.path.contains("drive-menu")),
        "and draws no drive menu"
    );
}

#[test]
fn a_pickers_place_row_opens_no_menu() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[(alpha_id.clone(), alpha.display().to_string())],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, &format!("place-{alpha_id}"));
    assert!(
        rt.state.place_menu.is_none(),
        "a picker offers no menu on its sidebar places"
    );
    assert!(
        !rt.elements().iter().any(|e| e.path.contains("place-menu")),
        "and draws no place menu"
    );
}

#[test]
fn a_volume_places_menu_ejects_it_and_refuses_to_rename_it_on_disk() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let file = stale_volume_places(&state);

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.drives = Drives::fixed(vec![mounted_drive("stick", alpha)]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let key = "place-volume:stick";
    assert!(
        rt.find(key).is_some(),
        "the volume place shows at its drive's mountpoint, not its stale stored path"
    );
    right_click(&mut rt, key);
    assert!(rt.state.place_menu.is_some(), "the place menu opens");
    assert!(
        rt.find("place-menu-item1").is_some(),
        "Eject is offered for the volume"
    );
    assert!(
        !menu_item_disabled(&rt, "place-menu-item1"),
        "and is enabled while mounted"
    );
    assert!(
        menu_item_disabled(&rt, "place-menu-item4"),
        "Rename on Disk is disabled for a volume"
    );

    click(&mut rt, "place-menu-item1");
    assert!(rt.state.place_menu.is_none(), "picking closes the menu");
    assert!(
        rt.state
            .drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "the menu ejected the drive"
    );
}

#[test]
fn renaming_a_volume_or_the_temp_folder_on_disk_is_refused() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let file = stale_volume_places(&state);

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.drives = Drives::fixed(vec![mounted_drive("stick", alpha.clone())]);

    let sheet = |id: &str| Sheet {
        kind: SheetKind::RenamePlace,
        targets: vec![id.to_owned()],
        name: id.to_owned(),
        names: String::new(),
        edit: TextEdit::new("Renamed"),
        error: None,
        missing: 0,
    };
    assert!(
        app.rename_place_on_disk(&sheet("volume:stick")).is_err(),
        "a volume's folder is its drive's, not the sidebar's to rename"
    );
    assert!(
        app.rename_place_on_disk(&sheet("temp")).is_err(),
        "and the temp folder stays the system's"
    );
    assert!(alpha.is_dir(), "nothing moved on disk");
    assert!(
        !dir.path().join("Renamed").exists(),
        "and no renamed folder appeared"
    );
}
