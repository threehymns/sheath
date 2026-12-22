//! Dialog, palette and sheet semantics, kept apart from `a11y.rs`: that file is already
//! over the pre-commit size limit (24,030 bytes against the 20,000-byte cap), so staging
//! any edit to it is refused until it is split. These tests are the dialogs slice its
//! shelf was meant to grow; move them there when the split happens. The tree helpers are
//! the same two `a11y.rs` keeps at its head.

use super::helpers::*;
use crate::keybinds::Action;
use rune::accesskit::{Node, Role, TreeUpdate};
use rune::{Key, KeyEvent, Mods, Tx};

/// The author key the text input inside `field_key`'s subtree names as its
/// active descendant: the kit input carries `aria-activedescendant`, its
/// palette wrapper does not.
fn active_descendant_author<'a>(tree: &'a TreeUpdate, field_key: &str) -> Option<&'a str> {
    let mut stack = vec![node(tree, field_key)];
    while let Some(current) = stack.pop() {
        if matches!(current.role(), Role::TextInput | Role::SearchInput) {
            let wanted = current.active_descendant()?;
            return tree
                .nodes
                .iter()
                .find(|(id, _)| *id == wanted)
                .and_then(|(_, n)| n.author_id());
        }
        stack.extend(
            current
                .children()
                .iter()
                .filter_map(|id| tree.nodes.iter().find(|(n, _)| n == id).map(|(_, n)| n)),
        );
    }
    None
}

fn node<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

#[test]
fn the_settings_dialog_is_named() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");

    let tree = rt.accessibility_tree();
    let dialog = node(&tree, "settings-dialog");
    assert_eq!(dialog.role(), Role::Dialog, "the settings read as a dialog");
    assert_eq!(dialog.label(), Some("Settings"), "and say their name");
}

#[test]
fn the_command_palette_panel_and_rows_read_their_state() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);

    let tree = rt.accessibility_tree();
    let panel = node(&tree, "command-bar");
    assert_eq!(panel.role(), Role::Dialog, "the palette reads as a dialog");
    assert_eq!(panel.label(), Some("Command palette"));
    let list = node(&tree, "command-list");
    assert_eq!(list.role(), Role::ListBox, "its commands are a listbox");
    assert_eq!(list.label(), Some("Commands"));

    // The highlighted row reads as the selected option, named by its command; its
    // neighbours read as unselected.
    let actions = rt.state.palette_actions();
    let first = actions[0];
    let row = node(&tree, &format!("command-{}", first.id()));
    assert_eq!(row.role(), Role::ListBoxOption);
    assert_eq!(row.label(), Some(first.label()));
    assert_eq!(
        row.is_selected(),
        Some(true),
        "the first row is highlighted"
    );
    assert!(!row.is_disabled(), "and it can run");
    // The field keeps the keyboard, so its active descendant is the
    // highlighted row: arrows move the announcement, not the focus.
    assert_eq!(
        active_descendant_author(&tree, "command-field"),
        Some(format!("command-{}", first.id()).as_str()),
        "the highlighted row starts as the field's active descendant"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let second = actions[1];
    let tree = rt.accessibility_tree();
    assert_eq!(
        node(&tree, &format!("command-{}", second.id())).is_selected(),
        Some(true),
        "Down moves the highlight with it"
    );
    assert_eq!(
        node(&tree, &format!("command-{}", first.id())).is_selected(),
        Some(false),
        "the row left behind is no longer selected"
    );
    assert_eq!(
        active_descendant_author(&tree, "command-field"),
        Some(format!("command-{}", second.id()).as_str()),
        "Down moves the active descendant with the highlight"
    );

    // A command that cannot run reads as disabled (and here, as the only match, it is
    // still the highlighted row Return would refuse).
    rt.key(KeyEvent {
        key: Key::Text("trash".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    let trash = node(&tree, "command-trash");
    assert_eq!(trash.role(), Role::ListBoxOption);
    assert_eq!(trash.label(), Some(Action::Trash.label()));
    assert!(trash.is_disabled(), "nothing is selected to trash");
    assert_eq!(
        trash.is_selected(),
        Some(true),
        "it is the highlighted match"
    );
}

#[test]
fn the_rename_sheet_field_is_labelled() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "f:notes.md");
    rt.state.begin_rename();
    rt.invalidate();
    rt.frame(0.1);

    let tree = rt.accessibility_tree();
    let field = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .filter(|node| matches!(node.role(), Role::TextInput | Role::SearchInput))
        .find(|node| node.label() == Some("New name"))
        .expect("the rename field names its purpose, not only its placeholder");
    // Contents, caret and selection ride along from the kit's text input;
    // Rune's own a11y tests cover those, so the label is this diff's proof.
    let _ = field;
}

/// Drives one landing (scan or size) with a fresh transaction per attempt
/// until it lands, then reads the announcements that landing queued.
fn announcements_of<F: FnMut(&mut crate::app::App, &mut Tx) -> bool>(
    app: &mut crate::app::App,
    mut land: F,
) -> Vec<(String, rune::LiveRegion)> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let mut tx = Tx::default();
        if land(app, &mut tx) {
            return tx
                .requested()
                .announcements()
                .map(|(text, how)| (text.to_owned(), how))
                .collect();
        }
        assert!(std::time::Instant::now() < until, "the landing never came");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn landed_results_announce_once() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("alpha").join("inner")).unwrap();
    std::fs::write(dir.path().join("alpha").join("inner").join("a.txt"), "abc").unwrap();
    let mut app = app(&dir);
    // Construction already landed the opening folder (its announcement went
    // to the settle transaction nobody reads), so this test spends its
    // assertions on landings after that: a size, a navigation, a reload.

    app.select_id("f:alpha");
    app.calculate_folder_size();
    let said = announcements_of(&mut app, |app, tx| app.land_folder_size(tx));
    assert_eq!(said.len(), 1, "the landed size is spoken once: {said:?}");
    assert_eq!(said[0].1, rune::LiveRegion::Polite);
    assert!(
        said[0].0.contains("size ready"),
        "and says the size landed: {}",
        said[0].0
    );

    app.navigate(dir.path().join("alpha"));
    let said = announcements_of(&mut app, |app, tx| app.land_scan(tx));
    assert_eq!(
        said.len(),
        1,
        "navigating lands a new folder, spoken once: {said:?}"
    );
    assert!(
        said[0].0.contains("Folder contents ready"),
        "and says it is ready: {}",
        said[0].0
    );

    app.reload();
    let said = announcements_of(&mut app, |app, tx| app.land_scan(tx));
    assert!(
        said.is_empty(),
        "a reload of the same folder does not repeat it: {said:?}"
    );

    // Leaving and returning is a new arrival: the announcement memory resets
    // on navigation (`show`), so the round trip speaks again — the same path
    // an archive exit takes back to its holding folder.
    app.navigate(dir.path().to_path_buf());
    let said = announcements_of(&mut app, |app, tx| app.land_scan(tx));
    assert_eq!(
        said.len(),
        1,
        "returning to a folder announces it again: {said:?}"
    );
}
