//! Dialog, palette and sheet semantics, kept apart from `a11y.rs`: that file is already
//! over the pre-commit size limit (24,030 bytes against the 20,000-byte cap), so staging
//! any edit to it is refused until it is split. These tests are the dialogs slice its
//! shelf was meant to grow; move them there when the split happens. The tree helpers are
//! the same two `a11y.rs` keeps at its head.

use super::helpers::*;
use crate::keybinds::Action;
use rune::accesskit::{Node, Role, TreeUpdate};
use rune::{Key, KeyEvent, Mods};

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
fn the_rename_sheet_field_is_labelled_and_carries_its_text() {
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
    // The kit supplies the contents and the selection in the tree, as it does the caret:
    // the sheet opens on the name stem chosen, extension kept.
    assert_eq!(
        field.value(),
        Some("notes.md"),
        "the field's text is in the tree"
    );
    let selection = field
        .text_selection()
        .expect("the field reports a selection");
    assert_eq!(selection.anchor.character_index, 0);
    assert_eq!(
        selection.focus.character_index, 5,
        "“notes” is the chosen part"
    );
}
