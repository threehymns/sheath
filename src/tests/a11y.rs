use super::helpers::*;
use crate::places::Places;
use rune::accesskit::{Node, Role, SortDirection, Toggled, TreeUpdate};
use rune::{Key, KeyEvent, Mods};

fn node<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

/// The node's children in the accessible tree, so ownership is checked rather than nodes
/// found anywhere in the flat update. A presentation wrapper has no node here; its children
/// are already the grid's.
fn children<'a>(tree: &'a TreeUpdate, parent: &Node) -> Vec<&'a Node> {
    parent
        .children()
        .iter()
        .filter_map(|id| {
            tree.nodes
                .iter()
                .find(|(node_id, _)| node_id == id)
                .map(|(_, node)| node)
        })
        .collect()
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
    let rows = app.listing.len();
    let columns = 1
        + usize::from(app.config.show_kind)
        + usize::from(app.config.show_size)
        + usize::from(app.config.show_modified);
    let file2_row = (0..app.listing.len())
        .find(|&index| {
            app.listing
                .row(index)
                .is_some_and(|entry| entry.id == "f:file2.txt")
        })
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

    // The list is one grid: the header row is its first row, and the scrolling body is a row
    // group in it, so the sort headers name the cells below them.
    let files = node(&tree, "file-table");
    assert_eq!(files.role(), Role::Grid);
    assert_eq!(files.label(), Some("Files"));
    assert_eq!(files.row_count(), Some(rows + 1), "the header row counts");
    assert_eq!(
        files.column_count(),
        Some(columns),
        "every column is counted"
    );
    let owners = children(&tree, files);
    let header = owners
        .iter()
        .find(|node| node.author_id() == Some("header"))
        .expect("the header row belongs to the grid");
    assert_eq!(header.role(), Role::Row);
    assert_eq!(header.row_index(), Some(0), "the header is row one");
    let name = children(&tree, header)
        .into_iter()
        .find(|node| node.author_id() == Some("name"))
        .expect("the Name header belongs to the header row");
    assert_eq!(name.role(), Role::ColumnHeader);
    assert_eq!(
        name.label(),
        Some("Name, sorted ascending"),
        "the sorted header says so in its name, not only its chevron"
    );
    assert_eq!(
        name.sort_direction(),
        Some(SortDirection::Ascending),
        "and carries the same state as aria-sort"
    );
    assert_eq!(name.column_index(), Some(0));

    let group = owners
        .iter()
        .find(|node| node.role() == Role::RowGroup)
        .expect("the body scrolls inside a row group of the grid");
    let body = children(&tree, group);
    let row = body
        .iter()
        .find(|node| node.author_id() == Some("f:file2.txt"))
        .expect("the file's row belongs to the grid's row group");
    assert_eq!(row.role(), Role::Row);
    assert_eq!(
        row.row_index(),
        Some(file2_row + 1),
        "the header takes row one"
    );
    for (key, column) in [
        ("cell-name-f:file2.txt", 0),
        ("cell-kind-f:file2.txt", 1),
        ("cell-size-f:file2.txt", 2),
        ("cell-modified-f:file2.txt", 3),
    ] {
        let cell = children(&tree, row)
            .into_iter()
            .find(|node| node.author_id() == Some(key))
            .unwrap_or_else(|| panic!("the cell {key} belongs to the row"));
        assert_eq!(cell.role(), Role::GridCell, "{key}");
        assert_eq!(cell.row_index(), Some(file2_row + 1), "{key}");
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
    let first = children(&tree, grid)
        .into_iter()
        .find(|node| node.author_id() == Some("grid-row:f:alpha"))
        .expect("the first visual row belongs to the grid");
    let tile = children(&tree, first)
        .into_iter()
        .find(|node| node.author_id() == Some("f:alpha"))
        .expect("the first tile belongs to the first row");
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

#[test]
fn a_row_that_moved_reads_its_new_place() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    // Reversing the name order moves rows whose stripes keep the same parity, so only the
    // row's place changed between the two frames.
    click(&mut rt, "name");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    for place in 0..rt.state.listing.len() {
        let entry = rt.state.listing.row(place).expect("a shown row");
        let row = node(&tree, &entry.id);
        assert_eq!(
            row.row_index(),
            Some(place + 1),
            "{} now reads as row {}",
            entry.name,
            place + 1
        );
        let cell = node(&tree, &format!("cell-name-{}", entry.id));
        assert_eq!(
            cell.row_index(),
            Some(place + 1),
            "{}'s name cell moved with it",
            entry.name
        );
    }
}

#[test]
fn selected_rows_and_tiles_read_as_selected() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    for key in ["f:file2.txt", "f:file10.txt", "f:notes.md"] {
        assert_eq!(
            node(&tree, key).is_selected(),
            Some(true),
            "{key} is in the selection"
        );
    }
    assert_ne!(
        node(&tree, "f:alpha").is_selected(),
        Some(true),
        "an unselected row does not read as selected"
    );

    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    for key in ["f:file2.txt", "f:file10.txt", "f:notes.md"] {
        assert_eq!(
            node(&tree, key).is_selected(),
            Some(true),
            "{key}'s tile is in the selection"
        );
    }
    assert_ne!(
        node(&tree, "f:alpha").is_selected(),
        Some(true),
        "an unselected tile does not read as selected"
    );
}

#[test]
fn sort_controls_name_their_sorted_state() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "size");
    assert_eq!(rt.state.sort_column().0, "size");
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, "size").label(),
        Some("Size, sorted ascending"),
        "the sorted header names its direction"
    );
    assert_eq!(
        node(&tree, "size").sort_direction(),
        Some(SortDirection::Ascending)
    );
    assert_eq!(
        node(&tree, "name").label(),
        Some("Name"),
        "an unsorted header is just its title"
    );
    assert_eq!(node(&tree, "name").sort_direction(), None);

    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, "grid-sort-size").label(),
        Some("Sort by Size, sorted ascending")
    );
    assert_eq!(
        node(&tree, "grid-sort-name").label(),
        Some("Sort by Name"),
        "an unsorted grid sort button names only its column"
    );
}

#[test]
fn a_focused_column_header_sorts_on_return() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "size");
    assert_eq!(
        rt.state.sort_column(),
        ("size", rune_kit::SortDir::Ascending),
        "the click sorts, as it always has"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.sort_column(),
        ("size", rune_kit::SortDir::Descending),
        "Return presses the focused header as a click does"
    );
}

#[test]
fn path_crumbs_are_links_except_the_current_folder() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let tree = rt.accessibility_tree();

    let links: Vec<Option<&str>> = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .filter(|node| node.role() == Role::Link)
        .map(|node| node.label())
        .collect();
    let components: Vec<String> = dir
        .path()
        .components()
        .map(|part| match part {
            std::path::Component::RootDir => "/".to_owned(),
            other => other.as_os_str().to_string_lossy().into_owned(),
        })
        .collect();
    assert!(
        links.len() >= 2,
        "every crumb but the current folder is a link: {links:?}"
    );
    for (label, component) in links.iter().zip(&components) {
        assert_eq!(
            *label,
            Some(component.as_str()),
            "a link carries the full name"
        );
    }
    assert!(
        !links
            .iter()
            .any(|label| label.is_some_and(|label| label.contains("current folder"))),
        "the current folder is not a link: {links:?}"
    );

    let last = components.last().expect("a tempdir has a last component");
    let current = format!("{last} (current folder)");
    let node = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.label() == Some(current.as_str()))
        .expect("the last crumb names itself the current folder");
    assert_ne!(node.role(), Role::Link);
}

#[test]
fn a_search_tile_names_its_folder_in_the_grid() {
    let dir = fixture();
    std::fs::create_dir_all(dir.path().join("alpha/deep")).unwrap();
    std::fs::write(dir.path().join("alpha/deep/notes-elsewhere.md"), "x").unwrap();
    let mut app = app(&dir);
    app.search.text = "notes".into();
    app.apply_filter();
    app.settle_find();
    let elsewhere = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "notes-elsewhere.md")
        .expect("the search reaches below")
        .id
        .clone();
    let own = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "notes.md")
        .expect("the folder's own match is listed")
        .id
        .clone();

    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, &elsewhere).label(),
        Some("notes-elsewhere.md, alpha/deep"),
        "a tile from below reads its folder as well as its name"
    );
    assert_eq!(
        node(&tree, &own).label(),
        Some("notes.md"),
        "the folder's own tile carries no folder to name"
    );
}

#[test]
fn the_terminal_grip_takes_focus_and_resizes_from_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(0.0);
    let tree = rt.accessibility_tree();
    assert_eq!(node(&tree, "terminal-screen").role(), Role::Terminal);
    assert_eq!(node(&tree, "terminal-screen").label(), Some("Terminal"));
    let grip = node(&tree, "terminal-grip");
    assert_eq!(
        grip.role(),
        Role::Splitter,
        "a focusable separator is a splitter"
    );
    assert_eq!(grip.label(), Some("Resize terminal"));

    let before = rt.state.term.height();
    click(&mut rt, "terminal-grip");
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    let grip_id = tree
        .nodes
        .iter()
        .find_map(|(id, node)| (node.author_id() == Some("terminal-grip")).then_some(*id));
    assert_eq!(grip_id, Some(tree.focus), "a press focuses the grip");

    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.term.height() > before + 1.0,
        "Up grows the pane: {} -> {}",
        before,
        rt.state.term.height()
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.term.height() < before + 1.0,
        "Down shrinks it back: {} -> {}",
        before,
        rt.state.term.height()
    );
}
