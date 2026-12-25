use super::helpers::*;
use crate::drives::{Drive, Drives};
use crate::places::{Places, Section};
use std::fs;
use std::time::Duration;

/// Runs frames until `done` holds, sleeping briefly between them so a worker's probe answer
/// can land. Returns whether the condition held before the timeout.
fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..5_000 {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

#[test]
fn an_open_sidebar_arms_the_probe_refresh_wake() {
    use rune::{Tx, WakeKey};

    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let mut tx = Tx::default();
    crate::app::poll(&mut rt.state, 0.0, &mut tx);
    assert!(
        tx.requested()
            .keyed_wakes()
            .any(|asked| asked.key == WakeKey::new(7)),
        "an idle open sidebar asks to wake again for its next probe refresh"
    );
}

#[test]
fn showing_the_window_marks_cached_probes_for_refresh() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    assert!(
        !rt.state.place_probes_dirty(),
        "a settled frame has no probe refresh pending"
    );
    rt.state.window_visibility(true);
    assert!(
        rt.state.place_probes_dirty(),
        "returning to the window asks for fresh place availability"
    );
}

#[test]
fn an_out_of_band_place_folder_creation_lands_without_reload() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let spot = dir.path().join("appears-later");
    let id = format!("folder:{}", spot.display());
    let key = format!("place-{id}");
    let file = state.path().join("places.kdl");
    write_places(&file, &[(id.clone(), spot.display().to_string())], "");

    let mut app = app(&dir);
    app.places = Places::at(file);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        rt.find(&key).is_none(),
        "the place folder does not exist yet"
    );

    fs::create_dir(&spot).unwrap();
    assert!(
        wait_for(|| {
            rt.state.settle_scan();
            rt.invalidate();
            rt.frame(0.0);
            rt.find(&key).is_some()
        }),
        "the periodic worker refresh finds a folder created outside the app"
    );
}

#[test]
fn dragging_a_place_down_moves_it_and_writes_the_file() {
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
    assert!(!file.exists() || fs::read_to_string(&file).unwrap().contains(&alpha_id));

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let alpha_key = format!("place-{alpha_id}");
    let second_key = format!("place-{second_id}");
    let (x, y) = rt.find(&alpha_key).expect("the first place is on screen");
    let (_, below) = rt.find(&second_key).expect("the second place is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, below);
    for _ in 0..10 {
        rt.frame(0.05);
    }
    let (_, lifted) = rt
        .find(&alpha_key)
        .expect("the row in hand is still on screen");
    assert!(
        lifted > y + 20.0,
        "the row in hand follows the pointer: {lifted} from {y}"
    );

    rt.pointer_up(x, below);
    rt.frame(0.05);

    let shown: Vec<&str> = rt
        .state
        .places
        .places(Section::Favourites)
        .iter()
        .map(|place| place.id.as_str())
        .take(2)
        .collect();
    assert_eq!(
        shown,
        [second_id.as_str(), alpha_id.as_str()],
        "the drop moved the place below its neighbour"
    );
    let text = fs::read_to_string(&file).unwrap();
    let second_at = text
        .find(&crate::rules::quote(&second_id))
        .expect("the second place is in the file");
    let alpha_at = text
        .find(&crate::rules::quote(&alpha_id))
        .expect("the dragged place is still in the file");
    assert!(second_at < alpha_at, "the file holds the new order: {text}");
    assert_eq!(
        rt.state.cwd.as_path(),
        dir.path(),
        "the release that ended the drag did not open the dragged place"
    );
    click(&mut rt, &alpha_key);
    assert_eq!(
        rt.state.cwd.as_path(),
        alpha.as_path(),
        "the release consumed the drag, so the next press opens the place"
    );
}

#[test]
fn a_place_that_is_not_on_screen_keeps_its_slot_and_unknown_nodes_survive() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let second = dir.path().join("second");
    fs::create_dir(&second).unwrap();
    let alpha = dir.path().join("alpha");
    let missing = dir.path().join("unplugged");
    let alpha_id = format!("folder:{}", alpha.display());
    let second_id = format!("folder:{}", second.display());
    let missing_id = format!("folder:{}", missing.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[
            (alpha_id.clone(), alpha.display().to_string()),
            (missing_id.clone(), missing.display().to_string()),
            (second_id.clone(), second.display().to_string()),
        ],
        "drives {\n    detect-external-drives #true\n}\n",
    );

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let alpha_key = format!("place-{alpha_id}");
    let second_key = format!("place-{second_id}");
    assert!(
        rt.find(&format!("place-{missing_id}")).is_none(),
        "the place whose folder is not there is not drawn"
    );
    let (x, y) = rt.find(&alpha_key).expect("the first place is on screen");
    let (_, below) = rt.find(&second_key).expect("the last place is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, below);
    rt.frame(0.05);
    rt.pointer_up(x, below);
    rt.frame(0.05);

    let text = fs::read_to_string(&file).unwrap();
    let second_at = text
        .find(&crate::rules::quote(&second_id))
        .expect("the second place is in the file");
    let missing_at = text
        .find(&crate::rules::quote(&missing_id))
        .expect("the missing place keeps its row in the file");
    let alpha_at = text
        .find(&crate::rules::quote(&alpha_id))
        .expect("the dragged place is still in the file");
    assert!(
        second_at < missing_at && missing_at < alpha_at,
        "the file holds the new order around the missing place: {text}"
    );
    assert!(
        text.contains("detect-external-drives #true"),
        "a node this release does not know survives the write: {text}"
    );
}

#[test]
fn dropping_a_folder_on_a_section_adds_it_as_a_place() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let source = dir.path().join("alpha");
    click(&mut rt, "f:alpha");
    let (x0, y0) = name_point(&rt, "f:alpha");
    let (section, _) = rt
        .presented("places-favourites")
        .expect("the favourites section is drawn");
    let (x1, y1) = (section[0] + 40.0, section[1] + 12.0);
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_place(),
        None,
        "the heading is not one of the place rows"
    );
    rt.pointer_up(x1, y1);
    rt.frame(0.1);

    assert!(source.is_dir(), "the drop did not move the folder");
    assert!(
        rt.state
            .places
            .places(Section::Favourites)
            .iter()
            .any(|place| place.path == source),
        "the folder is a favourite now"
    );
    let text = fs::read_to_string(&file).expect("the drop wrote the state file");
    assert!(
        text.contains(&crate::rules::quote(&format!(
            "folder:{}",
            source.display()
        ))),
        "the file names the folder: {text}"
    );
}

#[test]
fn dropping_between_places_inserts_there_with_a_preview() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    fs::create_dir(&inbox).unwrap();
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

    let (alpha_row, _) = rt
        .presented(&format!("place-{alpha_id}"))
        .expect("the first place is on screen");
    let (second_row, _) = rt
        .presented(&format!("place-{second_id}"))
        .expect("the second place is on screen");
    let (x, y) = (alpha_row[0] + 40.0, alpha_row[1] + alpha_row[3] + 1.0);

    let (x0, y0) = name_point(&rt, "f:inbox");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x, y);
    rt.frame(0.05);
    rt.frame(0.05);

    assert_eq!(
        rt.state.place_insert(),
        Some((Section::Favourites, 1)),
        "the pointer sits between the first and second place"
    );
    let (line, _) = rt
        .presented("place-insert")
        .expect("the insertion line marks where the rows would land");
    assert!(
        line[3] <= 2.5,
        "the line takes up no room of its own: {line:?}"
    );
    assert!(
        rt.find("drag-badge").is_some(),
        "the item itself previews under the pointer"
    );
    let (still, _) = rt
        .presented(&format!("place-{second_id}"))
        .expect("the second place is still drawn");
    assert!(
        (still[1] - second_row[1]).abs() < 0.5,
        "the rows stay where they are: {still:?} from {second_row:?}"
    );

    rt.pointer_up(x, y);
    rt.frame(0.1);

    let inbox_id = format!("folder:{}", inbox.display());
    let shown: Vec<&str> = rt
        .state
        .places
        .places(Section::Favourites)
        .iter()
        .map(|place| place.id.as_str())
        .take(3)
        .collect();
    assert_eq!(
        shown,
        [alpha_id.as_str(), inbox_id.as_str(), second_id.as_str()],
        "the drop inserted the folder between the two places"
    );
    let text = fs::read_to_string(&file).unwrap();
    let inbox_at = text
        .find(&crate::rules::quote(&inbox_id))
        .expect("the file names the new place");
    let second_at = text
        .find(&crate::rules::quote(&second_id))
        .expect("the second place is still in the file");
    assert!(
        inbox_at < second_at,
        "the file holds the new place before the second: {text}"
    );
    assert!(inbox.is_dir(), "the drop did not move the folder");
}

#[test]
fn a_file_place_opens_its_folder_with_the_file_selected() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let notes = dir.path().join("notes.md");
    let (x0, y0) = name_point(&rt, "f:notes.md");
    let (section, _) = rt
        .presented("places-favourites")
        .expect("the favourites section is drawn");
    let (x1, y1) = (section[0] + 40.0, section[1] + 12.0);
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(notes.is_file(), "the file did not move");

    click(&mut rt, "f:file2.txt");
    let key = format!("place-file:{}", notes.display());
    let (x, y) = rt.find(&key).expect("the file is a place now");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    rt.frame(0.1);

    assert_eq!(
        rt.state.cwd.as_path(),
        dir.path(),
        "the place opened the folder holding the file"
    );
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:notes.md"),
        "the file is selected"
    );
}

#[test]
fn a_place_from_a_later_release_keeps_its_id_and_label() {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:1A2B-3C4D\" name=\"Backup\" path=\"/run/media/backup\"\n}\n",
    )
    .unwrap();

    let places = Places::at(file);
    let first = &places.places(Section::Favourites)[0];
    assert_eq!(first.id, "volume:1A2B-3C4D");
    assert_eq!(first.name, "Backup");
    assert!(
        !first.is_available(),
        "an unplugged drive is remembered but not drawn"
    );
}

#[test]
fn the_sidebar_takes_the_folder_on_screen_as_a_place() {
    let dir = fixture();
    let mut app = app(&dir);
    app.navigate(dir.path().join("alpha"));

    app.add_current_place();

    let id = format!("folder:{}", dir.path().join("alpha").display());
    let place = app.places.get(&id).expect("the folder is a place now");
    assert_eq!(place.name, "alpha");
    assert!(!place.hidden);

    app.add_current_place();
    let count = app
        .places
        .places(crate::places::Section::Favourites)
        .iter()
        .filter(|place| place.path == dir.path().join("alpha"))
        .count();
    assert_eq!(count, 1, "adding it twice leaves one row");
}

#[test]
fn a_place_appears_and_disappears_as_its_folder_is_created_and_removed() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let spot = dir.path().join("ephemeral");
    let id = format!("folder:{}", spot.display());
    let key = format!("place-{id}");
    let file = state.path().join("places.kdl");
    write_places(&file, &[(id.clone(), spot.display().to_string())], "");

    let mut app = app(&dir);
    app.places = Places::at(file);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        rt.find(&key).is_none(),
        "a place whose folder does not exist is not drawn"
    );

    fs::create_dir(&spot).unwrap();
    rt.state.reload();
    rt.state.settle_scan();
    assert!(
        wait_for(|| {
            rt.state.settle_scan();
            rt.invalidate();
            rt.frame(0.0);
            rt.find(&key).is_some()
        }),
        "creating the folder brings its place row back"
    );

    // Unchanged frames reuse the built sidebar and its cached probes; no new probe epoch.
    let epoch = rt.state.place_probe_epoch();
    for _ in 0..20 {
        rt.invalidate();
        rt.frame(0.0);
    }
    assert_eq!(
        rt.state.place_probe_epoch(),
        epoch,
        "forced redraws with unchanged sidebar inputs do not re-probe places"
    );

    fs::remove_dir_all(&spot).unwrap();
    rt.state.reload();
    rt.state.settle_scan();
    assert!(
        wait_for(|| {
            rt.state.settle_scan();
            rt.invalidate();
            rt.frame(0.0);
            rt.find(&key).is_none()
        }),
        "removing the folder removes its place row"
    );

    fs::create_dir(&spot).unwrap();
    rt.state.reload();
    rt.state.settle_scan();
    assert!(
        wait_for(|| {
            rt.state.settle_scan();
            rt.invalidate();
            rt.frame(0.0);
            rt.find(&key).is_some()
        }),
        "recreating the folder brings its place row back again"
    );
}

#[test]
fn a_builtin_missing_at_open_appears_when_its_folder_is_created() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    // The builtin anchors under the real home folder, so point HOME at an empty one for the
    // load alone and put it back at once.
    // SAFETY: the test process owns its environment; the window where HOME differs covers
    // only this `Places::at` call.
    let previous = std::env::var_os("HOME");
    unsafe { std::env::set_var("HOME", home.path()) };
    let places = Places::at(file);
    unsafe {
        match &previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }

    let downloads = places
        .get("downloads")
        .expect("the builtin is kept even though its folder was missing at open");
    assert!(
        !downloads.is_available(),
        "and reads as unavailable while the folder is missing"
    );
    fs::create_dir(home.path().join("Downloads")).unwrap();
    assert!(
        places.get("downloads").unwrap().is_available(),
        "creating the folder makes the same place available without reopening the list"
    );
}

#[test]
fn a_place_highlights_for_a_folder_inside_it_but_a_closer_place_wins() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let nested = alpha.join("nested");
    fs::create_dir(&nested).unwrap();
    let dir_id = format!("folder:{}", dir.path().display());
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    write_places(
        &file,
        &[
            (dir_id.clone(), dir.path().display().to_string()),
            (alpha_id.clone(), alpha.display().to_string()),
        ],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.navigate(nested);
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    let tree = rt.accessibility_tree();
    let selected = |id: &str| {
        tree.nodes
            .iter()
            .find_map(|(_, node)| (node.author_id() == Some(id)).then_some(node.is_selected()))
            .unwrap_or_else(|| panic!("no sidebar row keyed {id:?}"))
    };
    assert_eq!(
        selected(&format!("place-{alpha_id}")),
        Some(true),
        "the innermost place holding the folder on screen is current"
    );
    assert_ne!(
        selected(&format!("place-{dir_id}")),
        Some(true),
        "its ancestor place is not also current"
    );
}

#[test]
fn dragging_onto_a_file_place_names_the_folder_it_lands_in() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    let mut rt = runtime(app);
    rt.frame(0.0);

    // Make notes.md a place the way the file-place test does, then drag a file from a
    // different folder onto it: the drop lands in notes.md's folder (the fixture root).
    let notes = dir.path().join("notes.md");
    let (x0, y0) = name_point(&rt, "f:notes.md");
    let (section, _) = rt
        .presented("places-favourites")
        .expect("the favourites section is drawn");
    let (x1, y1) = (section[0] + 40.0, section[1] + 12.0);
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);

    let alpha = dir.path().join("alpha");
    fs::write(alpha.join("inner.txt"), "inner").unwrap();
    rt.state.navigate(alpha);
    rt.state.settle_scan();
    rt.frame(0.1);

    let (x0, y0) = name_point(&rt, "f:inner.txt");
    let (x1, y1) = rt
        .find(&format!("place-file:{}", notes.display()))
        .expect("the file place is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.frame(0.05);

    let folder_name = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(
        rt.state.drag_preview().map(|preview| preview.label),
        Some(format!("Move “inner.txt” to “{folder_name}”")),
        "the preview names the holding folder, not the file place"
    );
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
}

#[test]
fn a_volume_place_with_a_stale_stored_path_shows_and_opens_at_its_drives_mountpoint() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n}\n",
    )
    .unwrap();

    let mut app = app(&dir);
    app.places = Places::at(file.clone());
    app.drives = Drives::fixed(vec![Drive {
        id: "volume:stick".to_owned(),
        name: "stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: Some(alpha.clone()),
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let key = "place-volume:stick";
    assert!(
        rt.find(key).is_some(),
        "the place shows although its stored path is gone"
    );
    click(&mut rt, key);
    rt.frame(0.1);

    assert_eq!(
        rt.state.cwd, alpha,
        "the place opened at the drive's live mountpoint"
    );
    assert_eq!(
        rt.state.places.get("volume:stick").unwrap().path,
        alpha,
        "and its stored path followed the remount"
    );
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&crate::rules::quote(&alpha.display().to_string())),
        "the file holds the new mountpoint: {text}"
    );
}

#[test]
fn an_unmounted_volume_place_stays_shown_and_its_row_mounts_it() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n}\n",
    )
    .unwrap();

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.drives = Drives::fixed(vec![Drive {
        id: "volume:stick".to_owned(),
        name: "stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: None,
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let key = "place-volume:stick";
    assert!(
        rt.find(key).is_some(),
        "a listed but unmounted volume keeps its place, like its drive row"
    );
    click(&mut rt, key);
    assert!(
        rt.state
            .drives
            .find("volume:stick")
            .is_some_and(Drive::is_mounted),
        "pressing the place mounts the drive"
    );
}

#[test]
fn a_focused_drive_row_opens_its_menu_from_the_keyboard() {
    use rune::{Key, KeyEvent, Mods};
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![Drive {
        id: "volume:stick".to_owned(),
        name: "stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: Some(dir.path().join("alpha")),
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    // Tab walks into the sidebar's focus group and lands on the drive row. (The row's own
    // eject button is a Tab stop of its own after the row — see
    // `tab_reaches_a_mounted_drives_eject_button` — and this menu, which the ContextMenu
    // key opens on the focused row exactly as a secondary press does, remains the other
    // keyboard path to ejecting.)
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.05);
    let tree = rt.accessibility_tree();
    let focused = tree
        .nodes
        .iter()
        .find_map(|(id, node)| (*id == tree.focus).then_some(node.author_id().map(str::to_owned)));
    assert_eq!(
        focused,
        Some(Some("drive-volume:stick".to_owned())),
        "Tab lands on the drive row"
    );

    rt.key(KeyEvent {
        key: Key::ContextMenu,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.drive_menu.is_some(),
        "the ContextMenu key opens the drive menu on the focused row"
    );
    assert!(rt.find("drive-menu-item2").is_some(), "Eject is offered");
}

#[test]
fn tab_reaches_a_mounted_drives_eject_button() {
    use rune::{Key, KeyEvent, Mods};
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![Drive {
        id: "volume:stick".to_owned(),
        name: "stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: Some(dir.path().join("alpha")),
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    fn focused_author_id(rt: &rune::Runtime<crate::app::App>) -> Option<String> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find_map(|(id, node)| {
                (*id == tree.focus).then_some(node.author_id().map(str::to_owned))
            })
            .flatten()
    }

    // Tab walks the window's stops in order: the sidebar group lands on this drive's row,
    // and the row's trailing eject button is a stop of its own after it, not passed by.
    let mut visited: Vec<Option<String>> = Vec::new();
    for _ in 0..8 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        let focused = focused_author_id(&rt);
        let done = focused.as_deref() == Some("drive-unmount-volume:stick");
        visited.push(focused);
        if done {
            break;
        }
    }
    assert!(
        visited
            .iter()
            .any(|id| id.as_deref() == Some("drive-volume:stick")),
        "Tab lands on the drive row on the way: {visited:?}"
    );
    assert_eq!(
        visited.last().and_then(|id| id.as_deref()),
        Some("drive-unmount-volume:stick"),
        "Tab reaches the eject button after its row: {visited:?}"
    );

    // It reads as the button it is, with its label, in the accessible tree.
    let tree = rt.accessibility_tree();
    let eject = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.author_id() == Some("drive-unmount-volume:stick"))
        .expect("the eject button has an accessibility node");
    assert_eq!(eject.role(), rune::accesskit::Role::Button);
    assert_eq!(eject.label(), Some("Unmount \u{201c}stick\u{201d}"));

    // And it presses from the keyboard, unmounting without opening the drive.
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state
            .drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "Space on the focused eject button unmounts the drive"
    );
}

/// An insert index counts the places on screen, volume-aware: a listed but unmounted
/// volume holds a visible slot (its stored path is gone), so inserting at the second
/// visible place lands between the volume and the next folder place, not at the end.
#[test]
fn inserting_at_a_visible_index_counts_a_listed_volume() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let second = dir.path().join("second");
    fs::create_dir(&second).unwrap();
    let alpha_id = format!("folder:{}", alpha.display());
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        format!(
            "favourites {{\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n    place {} name=\"alpha\" path={}\n}}\n",
            crate::rules::quote(&alpha_id),
            crate::rules::quote(&alpha.display().to_string()),
        ),
    )
    .unwrap();

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.drives = Drives::fixed(vec![Drive {
        id: "volume:stick".to_owned(),
        name: "stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: None,
    }]);

    assert!(app.places.insert(
        Section::Favourites,
        1,
        std::slice::from_ref(&second),
        &app.drives,
    ));

    let ids: Vec<&str> = app
        .places
        .places(Section::Favourites)
        .iter()
        .map(|place| place.id.as_str())
        .collect();
    let at = |id: &str| {
        ids.iter()
            .position(|held| *held == id)
            .expect("place listed")
    };
    let second_id = format!("folder:{}", second.display());
    assert_eq!(
        at(&second_id),
        at("volume:stick") + 1,
        "inserted at the second visible place, right after the volume: {ids:?}"
    );
    assert!(
        at(&second_id) < at(&alpha_id),
        "and before the folder place that was second: {ids:?}"
    );
}

/// A picker reads drives but never mounts or unmounts one: a row press on an unmounted
/// drive or volume place does nothing, eject does nothing, and a mounted drive or volume
/// still opens its folder for reading.
#[test]
fn a_picker_never_mounts_or_unmounts_a_drive() {
    use crate::app::pick::{Mode, Pick, Request};
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n    place \"volume:mounted\" name=\"Mounted\" path=\"/nonexistent/old-mounted\"\n}\n",
    )
    .unwrap();

    let mut app = app(&dir);
    app.places = Places::at(file);
    app.drives = Drives::fixed(vec![
        Drive {
            id: "volume:stick".to_owned(),
            name: "stick".to_owned(),
            device: "/dev/stick".to_owned(),
            mountpoint: None,
        },
        Drive {
            id: "volume:mounted".to_owned(),
            name: "mounted".to_owned(),
            device: "/dev/mounted".to_owned(),
            mountpoint: Some(alpha.clone()),
        },
    ]);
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

    app.open_drive("volume:stick");
    assert!(
        app.drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "pressing an unmounted drive row in a picker does not mount it"
    );
    app.open_place_by_id("volume:stick");
    assert!(
        app.drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "pressing an unmounted volume place in a picker does not mount it either"
    );
    assert_eq!(app.cwd, dir.path(), "and the window went nowhere");

    app.unmount_drive("volume:mounted");
    assert!(
        app.drives
            .find("volume:mounted")
            .is_some_and(Drive::is_mounted),
        "a picker never unmounts, by button or menu"
    );

    app.open_drive("volume:mounted");
    assert_eq!(
        app.cwd, alpha,
        "a mounted drive still opens in a picker, for reading"
    );
    app.navigate(dir.path().to_path_buf());
    app.open_place_by_id("volume:mounted");
    assert_eq!(
        app.cwd, alpha,
        "and a mounted volume place opens at its mountpoint"
    );
}
