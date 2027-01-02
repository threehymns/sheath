use super::helpers::*;
use crate::app::SettingsTab;
use crate::keybinds::Action;
use crate::places::Places;
use rune::accesskit::{Node, Role, SortDirection, Toggled, TreeUpdate};
use rune::{Key, KeyEvent, Mods, Tx};
use std::sync::{Arc, Condvar, Mutex};

pub(super) fn node<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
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
    assert_eq!(
        grid.row_count(),
        Some(rt.state.grid_rows()),
        "the grid counts its rows"
    );
    assert_eq!(
        grid.column_count(),
        Some(rt.state.grid_columns()),
        "the grid counts its columns"
    );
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

    let expected = |id: &str, relative: Option<&str>| {
        let entry = app.listing.find(id).expect("the match is listed");
        let head = match relative {
            Some(relative) => format!("{}, {}", entry.name, relative),
            None => entry.name.clone(),
        };
        format!(
            "{head}, {}, {}, {}",
            entry.kind(),
            crate::format::size(entry.size),
            crate::format::table_time(entry.modified, crate::clock::now())
        )
    };
    let elsewhere_label = expected(&elsewhere, Some("alpha/deep"));
    let own_label = expected(&own, None);

    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, &elsewhere).label(),
        Some(elsewhere_label.as_str()),
        "a tile from below reads its folder as well as its name"
    );
    assert_eq!(
        node(&tree, &own).label(),
        Some(own_label.as_str()),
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

#[test]
fn settings_tabs_are_tab_stops_naming_the_open_tab() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    assert_eq!(rt.state.settings, Some(SettingsTab::General));

    let tree = rt.accessibility_tree();
    for tab in SettingsTab::ALL {
        let node = node(&tree, &format!("settings-tab-{}", tab.id()));
        assert_eq!(node.role(), Role::Button, "{}", tab.label());
        assert_eq!(node.label(), Some(tab.label()), "{}", tab.label());
        assert_eq!(
            node.toggled(),
            Some(if tab == SettingsTab::General {
                Toggled::True
            } else {
                Toggled::False
            }),
            "{} reads as the open tab only when it is open",
            tab.label()
        );
    }

    // Pressing a tab focuses it, and Return on the focused tab presses it again
    // rather than reaching the settings' Done button.
    click(&mut rt, "settings-tab-keybinds");
    assert_eq!(rt.state.settings, Some(SettingsTab::Keybinds));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("settings-tab-keybinds"),
        "a press focuses the tab"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::Keybinds),
        "Return presses the focused tab, so Done does not close the settings"
    );
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, "settings-tab-keybinds").toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        node(&tree, "settings-tab-general").toggled(),
        Some(Toggled::False)
    );
}

#[test]
fn column_resize_grips_are_separators_that_resize_from_the_keyboard() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let tree = rt.accessibility_tree();
    let grip = node(&tree, "resize");
    assert_eq!(
        grip.role(),
        Role::Splitter,
        "a focusable separator is a splitter"
    );
    assert_eq!(grip.label(), Some("Resize Kind"));

    // Tab until the first grip (the Kind column's, in header order) takes focus.
    let mut visited: Vec<Option<String>> = Vec::new();
    let mut focused = false;
    for _ in 0..80 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        let author = focused_key(&rt);
        focused = author.as_deref() == Some("resize");
        visited.push(author);
        if focused {
            break;
        }
    }
    assert!(focused, "Tab reaches a resize grip: {visited:?}");

    let key = |rt: &mut rune::Runtime<crate::app::App>, key: Key, mods: Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.1);
    };
    // Stored widths snap to a 4pt grid, so the 150pt default takes the
    // one-step Right to 168, not 166.
    key(&mut rt, Key::Right, Mods::default());
    assert_eq!(
        rt.state.kind_width, 168.0,
        "Right widens the column by one step"
    );
    key(
        &mut rt,
        Key::Right,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        rt.state.kind_width, 232.0,
        "Shift+Right takes the coarse step"
    );
    key(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.kind_width, 216.0, "Left narrows it back");
    key(&mut rt, Key::Home, Mods::default());
    assert_eq!(
        rt.state.kind_width, 150.0,
        "Home resets the column, as a double press does"
    );
}

#[test]
fn sorting_reveals_the_focused_row() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "f:file00.txt");
    for _ in 0..4 {
        rt.key(KeyEvent {
            key: Key::PageDown,
            mods: Mods::default(),
        });
        rt.frame(0.1);
    }
    let focused = rt
        .state
        .listing
        .focused()
        .expect("PageDown focused a row")
        .to_owned();
    let before = scroll_offset(&rt);
    assert!(before > 0.0, "the walk scrolled down: {before}");

    // Reversing the name order carries the focused row to the other end of the
    // list, away from where the viewport rests.
    click(&mut rt, "name");
    assert_eq!(rt.state.sort_column().1, rune_kit::SortDir::Descending);
    for _ in 0..10 {
        rt.frame(0.1);
    }
    assert!(
        rt.presented(&focused).is_some(),
        "the focused row {focused} was scrolled back into view"
    );
    assert!(
        scroll_offset(&rt) < before - 100.0,
        "the viewport followed it up: {} -> {}",
        before,
        scroll_offset(&rt)
    );
}

#[test]
fn folders_first_reveals_the_focused_row() {
    let dir = long_folder(60);
    std::fs::create_dir(dir.path().join("zzzdir")).unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "f:zzzdir");
    assert_eq!(scroll_offset(&rt), 0.0, "the folder row starts at the top");

    // With folders no longer first, zzzdir falls to the end of the list. The switch is
    // clicked, not called between frames: a direct call would owe its reveal to a poll
    // that runs against the pre-sort tree, where the row is already on screen.
    click(&mut rt, "open-settings");
    click(&mut rt, "setting-folders-first");
    assert!(!rt.state.config.folders_first);
    for _ in 0..10 {
        rt.frame(0.1);
    }
    assert!(
        rt.presented("f:zzzdir").is_some(),
        "the focused folder was scrolled into view"
    );
    assert!(
        scroll_offset(&rt) > 0.0,
        "the viewport followed it down: {}",
        scroll_offset(&rt)
    );
}

/// Holds every worker of Rune's shared background pool, so a job submitted while it is held
/// stays queued and pending until the guard drops.
struct PoolHold {
    release: Arc<(Mutex<bool>, Condvar)>,
    _jobs: Vec<rune::Latest<()>>,
}

impl PoolHold {
    fn new() -> PoolHold {
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let mut hold = PoolHold {
            release: release.clone(),
            _jobs: Vec::new(),
        };
        let started = Arc::new((Mutex::new(0usize), Condvar::new()));
        for _ in 0..4 {
            let latest = rune::Latest::default();
            let release = release.clone();
            let started = started.clone();
            latest.request((), move |()| {
                {
                    let (lock, ready) = &*started;
                    let mut count = lock.lock().unwrap_or_else(|p| p.into_inner());
                    *count += 1;
                    ready.notify_all();
                }
                let (lock, ready) = &*release;
                let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
                while !*released {
                    released = ready.wait(released).unwrap_or_else(|p| p.into_inner());
                }
            });
            hold._jobs.push(latest);
        }
        let (lock, ready) = &*started;
        let mut count = lock.lock().unwrap_or_else(|p| p.into_inner());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while *count < 4 {
            let left = until.saturating_duration_since(std::time::Instant::now());
            assert!(
                !left.is_zero(),
                "the worker pool never took all four blockers"
            );
            let (next, _) = ready
                .wait_timeout(count, left)
                .unwrap_or_else(|p| p.into_inner());
            count = next;
        }
        hold
    }
}

impl Drop for PoolHold {
    fn drop(&mut self) {
        let (lock, ready) = &*self.release;
        *lock.lock().unwrap_or_else(|p| p.into_inner()) = true;
        ready.notify_all();
    }
}

#[test]
fn calculate_size_is_disabled_while_the_walk_is_pending() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "f:alpha");

    let tree = rt.accessibility_tree();
    let button = node(&tree, "calculate-size");
    assert_eq!(button.label(), Some("Calculate Size"));
    assert!(!button.is_disabled(), "the walk can be asked for");

    // Hold the background pool so the walk stays queued, and therefore pending, until the
    // frame that draws the button has been read.
    let hold = PoolHold::new();
    click(&mut rt, "calculate-size");
    let tree = rt.accessibility_tree();
    assert!(
        node(&tree, "calculate-size").is_disabled(),
        "the button is disabled while its walk is pending"
    );
    drop(hold);
}

#[test]
fn a_cut_entry_reads_as_cut_in_the_list_and_the_grid() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    app.run_action(Action::Cut, &mut tx);
    assert!(
        app.is_cut(&dir.path().join("file2.txt")),
        "cut rows are dimmed"
    );
    let mut rt = runtime(app);
    rt.frame(0.0);
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, "cell-name-f:file2.txt").label(),
        Some("file2.txt, cut"),
        "the list's name cell says the entry is cut, not only dimmed"
    );
    assert_eq!(
        node(&tree, "cell-name-f:notes.md").label(),
        Some("notes.md"),
        "an entry that is not cut carries no cut marker"
    );

    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    let cut_tile = node(&tree, "f:file2.txt")
        .label()
        .expect("the cut tile is named");
    assert!(
        cut_tile.contains("file2.txt") && cut_tile.contains(", cut"),
        "the grid tile says its entry is cut: {cut_tile}"
    );
    let plain_tile = node(&tree, "f:notes.md")
        .label()
        .expect("the plain tile is named");
    assert!(
        !plain_tile.contains("cut"),
        "a tile that is not cut carries no cut marker: {plain_tile}"
    );
}

#[test]
fn a_grid_tile_announces_its_kind_size_and_date() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.3);
    let tree = rt.accessibility_tree();
    let now = crate::clock::now();
    for id in ["f:file2.txt", "f:alpha"] {
        let entry = rt.state.listing.find(id).expect("the entry is listed");
        let size = if entry.is_dir {
            "—".to_owned()
        } else {
            crate::format::size(entry.size)
        };
        let expected = format!(
            "{}, {}, {}, {}",
            entry.name,
            entry.kind(),
            size,
            crate::format::table_time(entry.modified, now)
        );
        assert_eq!(
            node(&tree, id).label(),
            Some(expected.as_str()),
            "{id} reads the same kind, size and date its list cells carry"
        );
    }

    // An in-place refresh that changes an entry's size follows into the tile
    // label: the tile version carries the size, so the memo cannot serve the
    // old words for the new file.
    std::fs::write(dir.path().join("file2.txt"), b"now considerably longer").unwrap();
    // The reload lands on a worker: settle and frame until the listing
    // itself carries the new size, so the label assertion below measures
    // the tile memo, not the scan's timing.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        rt.state.reload();
        rt.state.settle_scan();
        rt.invalidate();
        rt.frame(0.1);
        rt.frame(0.1);
        let refreshed = rt
            .state
            .listing
            .find("f:file2.txt")
            .is_some_and(|entry| entry.size == 23);
        if refreshed {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "the reload never landed the new size"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let tree = rt.accessibility_tree();
    let entry = rt.state.listing.find("f:file2.txt").expect("still listed");
    let size = crate::format::size(entry.size);
    let label = node(&tree, "f:file2.txt").label().expect("tile named");
    assert!(
        label.contains(&size),
        "the tile label follows the refreshed size {size}: {label}"
    );
}

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
    let image = RgbaImage::from_pixel(width, height, Rgba(color));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn a_grid_tile_announces_whether_its_thumbnail_loaded() {
    let dir = fixture();
    std::fs::write(
        dir.path().join("photo.png"),
        png_bytes(64, 48, [30, 160, 200, 255]),
    )
    .unwrap();
    // Sniffed as a picture but will not decode, so it keeps no thumbnail.
    std::fs::write(dir.path().join("broken.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.settle_thumbs();
    rt.frame(0.1);
    click(&mut rt, "toggle-layout");
    rt.state.settle_thumbs();
    rt.frame(0.1);
    assert!(
        rt.find("thumb-f:photo.png").is_some(),
        "the grid draws the decoded picture as the tile"
    );
    let tree = rt.accessibility_tree();
    let photo = node(&tree, "f:photo.png")
        .label()
        .expect("the picture's tile is named");
    assert!(
        photo.contains("thumbnail loaded"),
        "a tile showing its thumbnail says so: {photo}"
    );
    for id in ["f:broken.png", "f:file2.txt"] {
        let label = node(&tree, id).label().expect("the tile is named");
        assert!(
            !label.contains("thumbnail"),
            "{id} has no thumbnail to announce: {label}"
        );
    }
}
