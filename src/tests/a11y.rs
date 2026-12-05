use super::helpers::*;
use crate::places::Places;
use rune::accesskit::{Node, Role, Toggled, TreeUpdate};
use rune::{Key, KeyEvent, Mods};

fn node<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

#[test]
fn the_shell_reads_its_places_controls_and_current_folder() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let places_file = state.path().join("places.kdl");
    let id = format!("folder:{}", dir.path().display());
    write_places(
        &places_file,
        &[(id.clone(), dir.path().display().to_string())],
        "",
    );

    let mut app = app(&dir);
    app.places = Places::at(places_file);
    let rows = app.visible.len();
    let columns = 1
        + usize::from(app.config.show_kind)
        + usize::from(app.config.show_size)
        + usize::from(app.config.show_modified);
    let file2_row = app
        .visible
        .iter()
        .position(|&i| app.entries[i].id == "f:file2.txt")
        .expect("the fixture lists file2.txt");
    let mut rt = runtime(app);
    rt.frame(0.0);
    let tree = rt.accessibility_tree();

    // The list is named, and its two sections are named groups around their places.
    let list = node(&tree, "sidebar-list");
    assert_eq!(list.role(), Role::List);
    assert_eq!(list.label(), Some("Places"));
    for (key, title) in [
        ("places-favourites", "Favourites"),
        ("places-locations", "Locations"),
    ] {
        let section = node(&tree, key);
        assert_eq!(section.role(), Role::Group, "{key}");
        assert_eq!(section.label(), Some(title), "{key}");
    }

    // The place on screen reads its name and that it is the folder shown.
    let place = node(&tree, &format!("place-{id}"));
    assert_eq!(place.role(), Role::ListItem);
    assert_eq!(
        place.label(),
        dir.path().file_name().unwrap().to_str(),
        "the row says the name it shows"
    );
    assert_eq!(place.is_selected(), Some(true));

    // The path bar is the window's context, not an unnamed group of controls.
    let folder = format!("Current folder: {}", dir.path().display());
    let path = node(&tree, "path-bar");
    assert_eq!(path.role(), Role::Navigation);
    assert_eq!(path.label(), Some(folder.as_str()));

    // The toolbar's controls read by name.
    for (key, label) in [
        ("nav-back", "Back"),
        ("nav-forward", "Forward"),
        ("nav-up", "Enclosing Folder"),
        ("toggle-layout", "Grid Layout"),
    ] {
        assert_eq!(node(&tree, key).label(), Some(label), "{key}");
    }
    // A field's name is on the editor inside its box, as rune-kit lays it out.
    let search = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| matches!(node.role(), Role::TextInput | Role::SearchInput))
        .expect("the search field is a text input");
    assert_eq!(search.label(), Some("Search this folder and below"));

    // The list's sort headers read their column's name.
    let name = node(&tree, "name");
    assert_eq!(name.role(), Role::ColumnHeader);
    assert_eq!(name.label(), Some("Name"));

    // The list is a grid with a known size, its rows numbered and its cells placed in the
    // columns the reader announces.
    let files = node(&tree, "files-table");
    assert_eq!(files.role(), Role::Grid);
    assert_eq!(files.label(), Some("Files"));
    assert_eq!(files.row_count(), Some(rows), "every row is counted");
    assert_eq!(
        files.column_count(),
        Some(columns),
        "every column is counted"
    );
    let row = node(&tree, "f:file2.txt");
    assert_eq!(row.role(), Role::Row);
    assert_eq!(row.row_index(), Some(file2_row), "the row says where it is");
    for (key, column) in [
        ("cell-name-f:file2.txt", 0),
        ("cell-kind-f:file2.txt", 1),
        ("cell-size-f:file2.txt", 2),
        ("cell-modified-f:file2.txt", 3),
    ] {
        let cell = node(&tree, key);
        assert_eq!(cell.role(), Role::GridCell, "{key}");
        assert_eq!(cell.column_index(), Some(column), "{key}");
    }

    // The sidebar toggle says which way it will go.
    let toggle = node(&tree, "sidebar-toggle");
    assert_eq!(toggle.role(), Role::Button);
    assert_eq!(toggle.label(), Some("Hide sidebar"));
    assert_eq!(toggle.is_expanded(), Some(true));

    // The layout toggle is a mode, so its name stays put and its pressed state says which
    // layout is showing instead of the name naming the action.
    assert_eq!(
        node(&tree, "toggle-layout").toggled(),
        Some(Toggled::False),
        "the list is showing"
    );
    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    let layout = node(&tree, "toggle-layout");
    assert_eq!(
        layout.label(),
        Some("Grid Layout"),
        "the name says the mode, not the next action"
    );
    assert_eq!(layout.toggled(), Some(Toggled::True), "the grid is showing");

    // The grid says the same: a counted grid whose tiles are placed cells, and whose first
    // row starts the numbering.
    let grid = node(&tree, "files-table");
    assert_eq!(grid.role(), Role::Grid);
    assert_eq!(grid.label(), Some("Files"));
    assert!(grid.row_count().is_some(), "the grid counts its rows");
    let columns = grid.column_count().expect("the grid counts its columns");
    assert!(columns >= 1);
    let tile = node(&tree, "f:alpha");
    assert_eq!(tile.role(), Role::GridCell);
    assert_eq!(tile.row_index(), Some(0), "the first visual row");
    assert_eq!(tile.column_index(), Some(0), "the first tile in that row");
}

#[test]
fn the_sidebar_grip_takes_focus_and_resizes_from_the_keyboard() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let before = rt
        .presented("sidebar-grip")
        .expect("the grip is on screen")
        .0[0];

    click(&mut rt, "sidebar-grip");
    let tree = rt.accessibility_tree();
    let grip = tree
        .nodes
        .iter()
        .find_map(|(id, node)| (node.author_id() == Some("sidebar-grip")).then_some(*id));
    assert_eq!(grip, Some(tree.focus), "a press focuses the grip");

    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let after = rt.presented("sidebar-grip").expect("the grip stays").0[0];
    assert!(
        after > before + 1.0,
        "Right widens the sidebar: {before} -> {after}"
    );
}
