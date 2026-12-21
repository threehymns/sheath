//! The extension and Scripts entries for the row and folder context menus.

use crate::app::App;
use rune_kit::{MenuEntry, MenuItem, glyphs};

/// One extension or Scripts item, with its submenu kept as a submenu. `empty` says which menu
/// is closing so activating an item clears the one it was opened from.
pub(super) fn nautilus_item(s: &App, item: &crate::nautilus::Item, empty: bool) -> MenuItem {
    let icon = if item.children.is_empty() {
        &glyphs::FILE
    } else {
        &glyphs::FOLDER
    };
    let mut entry = MenuItem::new(item.label.clone())
        .icon(icon)
        .disabled(!item.sensitive);
    if item.children.is_empty() {
        let click = s.nautilus.click(item);
        entry = entry.on_select(move |s: &mut App| {
            // Activate while this menu is the loaded one, then close it.
            if let Some(click) = click.clone() {
                s.activate_nautilus(click);
            }
            if empty {
                s.close_empty_menu();
            } else {
                s.close_menu();
            }
        });
    } else {
        let index = item.index;
        let children: Vec<MenuEntry> = item
            .children
            .iter()
            .map(|child| MenuEntry::item(nautilus_item(s, child, empty)))
            .collect();
        entry = entry
            .submenu(children, s.nautilus.submenu_open(index))
            .on_submenu(move |s: &mut App, open| s.nautilus.set_submenu(index, open));
    }
    entry
}
