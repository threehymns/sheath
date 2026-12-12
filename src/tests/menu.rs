use super::helpers::*;
use crate::app::{App, SheetKind};
use rune::accesskit::{Role, Toggled};
use rune::{Key, KeyEvent, Mods, Runtime};
use std::fs;

/// The open menu's role and name, read from the accessible tree the way a screen reader does.
fn open_menu(rt: &Runtime<App>, key: &str) -> (Role, Option<String>) {
    let tree = rt.accessibility_tree();
    let menu = tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no menu keyed {key:?}"));
    (menu.role(), menu.label().map(str::to_owned))
}

#[test]
fn right_clicking_a_row_opens_the_menu_and_rename_opens_a_focused_sheet() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:notes.md"));
    assert!(rt.state.menu.is_some(), "the row menu opens at the press");
    assert!(rt.find("row-menu-item0").is_some());
    assert_eq!(
        open_menu(&rt, "row-menu-menu"),
        (Role::Menu, Some("File actions".to_owned()))
    );
    assert!(
        rt.find("row-menu-item2").is_some(),
        "Open Terminal Here sits beside Reveal"
    );

    click(&mut rt, "row-menu-item4");
    assert!(rt.state.menu.is_none(), "picking an item closes the menu");
    assert_eq!(
        rt.state.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Rename)
    );
    assert!(rt.find("rename-dialog").is_some());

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

    assert!(rt.state.sheet.is_none());
    assert!(!dir.path().join("notes.md").exists());
    assert!(dir.path().join("renamed.md").exists());
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:renamed.md"));
}

#[test]
fn the_row_menu_offers_move_and_trash_for_the_clicked_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:file2.txt");
    assert!(rt.find("row-menu-item5").is_some(), "Move is in the menu");
    assert!(rt.find("row-menu-item7").is_some(), "Trash is in the menu");

    click(&mut rt, "row-menu-item7");
    assert_eq!(
        rt.state.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Trash)
    );
    assert!(rt.find("trash-dialog").is_some());
}

#[test]
fn right_clicking_any_column_opens_the_menu_for_that_row() {
    let dir = fixture();
    let (size, date) = {
        let mut rt = runtime(app(&dir));
        rt.frame(0.0);
        (
            rt.find("size").expect("the size header is on screen").0,
            rt.find("modified").expect("the date header is on screen").0,
        )
    };
    for x in [300.0, size - 46.5, size, date - 79.5, date] {
        let mut rt = runtime(app(&dir));
        rt.frame(0.0);
        let (_, y) = rt.find("f:file10.txt").expect("the row is on screen");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.1);

        assert!(rt.state.menu.is_some(), "the menu opens at x = {x}");
        assert_eq!(rt.state.listing.focused().as_deref(), Some("f:file10.txt"));
    }
}

#[test]
fn escape_and_an_outside_press_close_the_row_menu() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    assert!(rt.state.menu.is_some());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.menu.is_none());

    right_click(&mut rt, "f:notes.md");
    assert!(rt.state.menu.is_some());
    click(&mut rt, "path-bar");
    assert!(rt.state.menu.is_none());
}

#[test]
fn the_row_menu_offers_to_hide_an_entry_a_rule_revealed() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "entry-rule \"secret\" {{\n    match path=\"{}\"\n    hidden #false\n}}\n",
            dir.path().join(".secret").display()
        ),
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        names(&rt.state).contains(&".secret"),
        "the rule keeps the dot file on screen"
    );

    right_click(&mut rt, "f:.secret");
    click(&mut rt, "row-menu-item17");
    let elements = rt.elements();
    let labels: Vec<&str> = elements
        .iter()
        .filter_map(|element| element.text.as_deref())
        .collect();
    assert!(
        labels.contains(&"Always Hide This Entry"),
        "the menu reads the row as shown: {labels:?}"
    );
}

#[test]
fn the_row_menu_rules_submenu_opens_and_picks_a_rule() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    assert!(
        rt.find("row-menu-item17").is_some(),
        "Rules is in the row menu"
    );
    assert!(
        rt.find("row-menu-item17-sub-item1").is_none(),
        "submenu is not open yet"
    );

    click(&mut rt, "row-menu-item17");
    assert!(
        rt.find("row-menu-item17-sub-item0").is_some(),
        "Save This Layout as a Rule is in the submenu"
    );
    assert!(
        rt.find("row-menu-item17-sub-item1").is_some(),
        "Show All Rules is in the submenu"
    );
    assert!(
        rt.find("row-menu-item17-sub-item2").is_some(),
        "Always Hide This Entry is in the submenu"
    );

    click(&mut rt, "row-menu-item17-sub-item1");
    assert!(rt.state.menu.is_none(), "picking closes the menu");
    assert!(!rt.state.menu_rules, "picking resets menu_rules");
    assert!(
        rt.state.rule_picker.is_some(),
        "Show All Rules opens the rule picker"
    );
}

#[test]
fn the_row_menu_copies_and_duplicates_the_clicked_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    click(&mut rt, "row-menu-item9");
    assert!(rt.state.clipboard.is_some(), "Copy fills the clipboard");

    right_click(&mut rt, "f:notes.md");
    click(&mut rt, "row-menu-item12");
    rt.frame(0.1);
    assert!(
        dir.path().join("notes copy.md").exists(),
        "Duplicate copies the row"
    );
}

#[test]
fn the_row_menu_keeps_a_selection_it_lands_in() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    right_click(&mut rt, "f:file10.txt");
    assert_eq!(
        rt.state.selection_len(),
        3,
        "a right-click inside the selection acts on all of it"
    );
    assert_eq!(rt.state.selection_len(), 3);

    rt.state.close_menu();
    rt.invalidate();
    rt.frame(0.1);
    right_click(&mut rt, "f:alpha");
    assert_eq!(
        rt.state.selected_ids(),
        ["f:alpha"],
        "a right-click outside the selection selects that row alone"
    );
}

#[test]
fn right_clicking_past_the_last_row_opens_the_folders_own_menu() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let ([x, y, w, h], _) = rt.presented("files-table").expect("the list is on screen");
    let (at_x, at_y) = (x + w * 0.5, y + h - 24.0);
    rt.secondary_down(at_x, at_y);
    rt.secondary_up(at_x, at_y);
    rt.frame(0.1);

    assert!(rt.state.empty_menu.is_some(), "the folder's menu opens");
    assert!(
        rt.state.listing.focused().is_none(),
        "the press left the selection alone"
    );
    assert!(
        rt.find("empty-menu-item0").is_some(),
        "New Folder is offered"
    );
    assert_eq!(
        open_menu(&rt, "empty-menu-menu").1.as_deref(),
        Some("Folder actions")
    );

    click(&mut rt, "empty-menu-item0");
    assert!(rt.state.empty_menu.is_none(), "picking an item closes it");
    assert!(dir.path().join("New Folder").is_dir());
}

/// The point on a menu item carrying `label`, for menus whose item order is not the point.
fn menu_label_point(rt: &Runtime<App>, label: &str) -> (f32, f32) {
    let rect = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(label))
        .map(|e| e.rect)
        .unwrap_or_else(|| panic!("no menu item labelled {label:?}"));
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

fn click_menu_label(rt: &mut Runtime<App>, label: &str) {
    let (x, y) = menu_label_point(rt, label);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
}

#[test]
fn a_folder_rows_menu_makes_a_folder_in_it_and_adds_it_to_the_sidebar() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:alpha");
    assert!(rt.find("row-menu-item0").is_some());
    click_menu_label(&mut rt, "New Folder");
    assert!(
        dir.path().join("alpha").join("New Folder").is_dir(),
        "New Folder from a folder's menu lands in that folder"
    );

    right_click(&mut rt, "f:alpha");
    click_menu_label(&mut rt, "Add This Folder to the Sidebar");
    assert!(
        rt.state
            .places
            .places(crate::places::Section::Favourites)
            .iter()
            .any(|place| place.path == dir.path().join("alpha")),
        "the folder joined the sidebar from its own menu"
    );
}

#[test]
fn a_file_rows_menu_names_the_name_but_makes_no_folder() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    let labels: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("row-menu"))
        .filter_map(|e| e.text)
        .collect();
    assert!(
        labels.iter().any(|label| label == "Copy Name"),
        "Copy Name stands beside Copy Path: {labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label == "New Folder"),
        "a file takes no New Folder of its own: {labels:?}"
    );
}

#[test]
fn the_folders_own_menu_opens_a_terminal_here() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let ([x, y, w, h], _) = rt.presented("files-table").expect("the list is on screen");
    rt.secondary_down(x + w * 0.5, y + h - 24.0);
    rt.secondary_up(x + w * 0.5, y + h - 24.0);
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_some());

    click_menu_label(&mut rt, "Open Terminal Here");
    assert!(rt.state.empty_menu.is_none(), "picking an item closes it");
    assert!(
        rt.state.term.is_open(),
        "the pane opens, as the row menu's does"
    );
}

#[test]
fn the_grid_toolbar_opens_the_column_menu() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    right_click(&mut rt, "grid-toolbar");
    assert!(
        rt.state.header_menu.is_some(),
        "columns can be re-shown from the grid, as from the list header"
    );
}

#[test]
fn the_folders_menus_paste_lands_in_the_folder_on_screen_not_the_selection() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.run_action(crate::keybinds::Action::Copy, &mut rune::Tx::default());
    // A folder is the one selection when the empty space is right-clicked: the ordinary
    // paste would land inside it, this menu's paste answers for the folder on screen.
    app.select_id("f:alpha");
    let mut rt = runtime(app);
    rt.frame(0.0);

    let ([x, y, w, h], _) = rt.presented("files-table").expect("the list is on screen");
    rt.secondary_down(x + w * 0.5, y + h - 24.0);
    rt.secondary_up(x + w * 0.5, y + h - 24.0);
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_some());

    click_menu_label(&mut rt, "Paste");
    for _ in 0..10 {
        rt.frame(0.05);
    }
    rt.state.settle_scan();

    assert!(
        dir.path().join("file2 copy.txt").exists(),
        "the paste landed in the folder on screen"
    );
    assert!(
        !dir.path().join("alpha").join("file2.txt").exists(),
        "and not inside the selected folder"
    );
}

#[test]
fn a_pickers_row_menu_leaves_out_the_actions_that_change_things() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, "f:notes.md");
    assert!(rt.find("row-menu-item0").is_some(), "Open is still offered");
    assert!(
        rt.find("row-menu-item1").is_some(),
        "Reveal in File Manager follows it"
    );
    assert!(
        rt.find("row-menu-item2").is_some(),
        "and Copy Name follows it, a clipboard read like Copy Path"
    );
    assert!(
        rt.find("row-menu-item3").is_some(),
        "and Copy Path ends the menu, since a picker draws no terminal pane"
    );
    assert!(
        rt.find("row-menu-item4").is_none(),
        "nothing after it is offered: no shell, rename, move, trash, delete, cut, paste,\n         duplicate, alias or rule writes something"
    );
}

#[test]
fn a_pickers_folder_menu_offers_no_new_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let ([x, y, w, h], _) = rt.presented("files-table").expect("the list is on screen");
    let (at_x, at_y) = (x + w * 0.5, y + h - 24.0);
    rt.secondary_down(at_x, at_y);
    rt.secondary_up(at_x, at_y);
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_some(), "the folder's menu opens");

    // The first row is Select All in a dialog: making a folder is left out, not merely moved.
    click(&mut rt, "empty-menu-item0");
    assert!(!dir.path().join("New Folder").exists());
    assert!(
        rt.state.selection_len() > 0,
        "the first row is Select All, as its position promises"
    );
}

#[test]
fn right_clicking_a_header_keeps_or_drops_a_column() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    assert!(
        rt.find("kind").is_some(),
        "the Kind column is there to begin with"
    );

    let (x, y) = rt.find("name").expect("the name header is on screen");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    assert!(rt.state.header_menu.is_some(), "the header menu opens");
    assert!(
        rt.find("header-menu-item0").is_some(),
        "the Kind column is offered"
    );
    assert_eq!(
        open_menu(&rt, "header-menu-menu").1.as_deref(),
        Some("Column options")
    );

    click(&mut rt, "header-menu-item0");
    assert!(
        rt.state.header_menu.is_none(),
        "picking one closes the menu"
    );
    assert!(!rt.state.config.show_kind, "the column is dropped");
    assert!(rt.find("kind").is_none());
    assert!(rt.find("size").is_some(), "the others stay");

    let (x, y) = rt.find("name").expect("the name header is still there");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    click(&mut rt, "header-menu-item4");
    assert!(
        !rt.state.config.folders_first,
        "the menu also flips the folders-first setting"
    );
}

#[test]
fn the_header_menu_draws_the_folders_first_shortcut() {
    let dir = fixture();
    let mut app = app(&dir);
    app.set_binding(
        crate::keybinds::Action::ToggleFoldersFirst,
        Some(&"f6".parse().unwrap()),
    )
    .expect("F6 is free");
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (x, y) = rt.find("name").expect("the name header is on screen");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    assert!(rt.state.header_menu.is_some(), "the header menu opens");
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.path.contains("header-menu") && e.text.as_deref() == Some("F6")),
        "Folders First carries its chord, as the other toggles' items do"
    );
}

#[test]
fn the_header_menu_items_read_their_checked_state() {
    let dir = fixture();
    let mut app = app(&dir);
    app.config.show_size = false;
    app.config.folders_first = false;
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (x, y) = rt.find("name").expect("the name header is on screen");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    assert!(rt.state.header_menu.is_some(), "the header menu opens");

    let tree = rt.accessibility_tree();
    let toggled = |key: &str| {
        tree.nodes
            .iter()
            .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node.toggled()))
            .unwrap_or_else(|| panic!("no menu item keyed {key:?}"))
    };
    let label = |key: &str| {
        tree.nodes
            .iter()
            .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node.label()))
            .unwrap_or_else(|| panic!("no menu item keyed {key:?}"))
            .map(str::to_owned)
    };
    assert_eq!(label("header-menu-item0").as_deref(), Some("Kind Column"));
    assert_eq!(
        toggled("header-menu-item0"),
        Some(Toggled::True),
        "Kind starts shown, so its item is checked"
    );
    assert_eq!(
        toggled("header-menu-item1"),
        Some(Toggled::False),
        "Size starts hidden, so its item is unchecked"
    );
    assert_eq!(
        toggled("header-menu-item2"),
        Some(Toggled::True),
        "Date Modified starts shown, so its item is checked"
    );
    assert_eq!(label("header-menu-item4").as_deref(), Some("Folders First"));
    assert_eq!(
        toggled("header-menu-item4"),
        Some(Toggled::False),
        "Folders First starts off, so its item is unchecked"
    );
}
