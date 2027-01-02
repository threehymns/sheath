use crate::app::{App, FILES, GRID_ROW_HEIGHT, ROW_HEIGHT};
use crate::keybinds::Action;
use actions_ui::PaletteHost;
use rune::{Key, KeyEvent, Tx};

pub fn on_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    // A picker has no commands beyond choosing: Escape, Return, the list keys and the view
    // shortcuts are all it answers, so no rename or trash chord can reach the rows it shows.
    // Typeahead stays here, after the picker's own keys: the rows' viewport also calls
    // `pick_key` first, and a letter it declines must be matched once, not buffered twice.
    if s.pick.is_some() {
        return s.pick_key(event, tx) || s.typeahead_key(event, tx);
    }
    if s.palette.is_some() {
        return s.palette_key(event, tx);
    }
    if s.rule_picker.is_some() {
        match event.key {
            Key::Escape => s.close_rule_picker(),
            Key::Down => s.rule_picker_move(1, tx),
            Key::Up => s.rule_picker_move(-1, tx),
            Key::PageDown => s.rule_picker_move(5, tx),
            Key::PageUp => s.rule_picker_move(-5, tx),
            Key::Home => {
                let count = s.rules.rules.len() as isize;
                s.rule_picker_move(-count, tx);
            }
            Key::End => {
                let count = s.rules.rules.len() as isize;
                s.rule_picker_move(count, tx);
            }
            Key::Enter => s.confirm_rule_picker(),
            _ => return false,
        }
        return true;
    }
    if s.sheet.is_some()
        || s.menu.is_some()
        || s.empty_menu.is_some()
        || s.header_menu.is_some()
        || s.place_menu.is_some()
        || s.drive_menu.is_some()
    {
        return false;
    }
    if s.settings.is_some() {
        return s.settings_window_key(event, tx);
    }
    if s.place_rename.is_some() {
        return false;
    }
    // The terminal's search field takes the keys it needs while it has them: Escape closes it,
    // Return walks the matches, and everything else is text for the field, not the shell.
    let terminal_search = s.term.searching() && s.term.search_field_focused();
    if terminal_search && !event.mods.cmd && !event.mods.ctrl && !event.mods.alt {
        return false;
    }
    // A shell with the keyboard keeps every key, Ctrl-C and Escape included. Only the pane's own
    // chords and the commands that leave the pane reach the app while it has focus.
    if s.term.is_open() && s.term.focus && !terminal_search {
        if s.terminal_chord(event, tx) {
            s.terminal_frame(tx);
            return true;
        }
        for action in [
            Action::CommandBar,
            Action::OpenSettings,
            Action::OpenTerminal,
        ] {
            if s.keybinds.matches(action, event) {
                s.perform(action, tx);
                return true;
            }
        }
        if s.term.key(event) {
            s.terminal_frame(tx);
            return true;
        }
    }
    let mods = event.mods;
    // Clicking the file list focuses its viewport, and that viewport has no keys of its own: a
    // letter typed after a click is still a name to jump to, not another control's input.
    let focus = tx.focused();
    let listing = focus == Some(FILES);
    let typing = focus.is_some_and(|key| key.ends_with("input"));
    let guarded = [
        Action::FocusSearch,
        Action::Rename,
        Action::Move,
        Action::Trash,
        Action::Delete,
        Action::Copy,
        Action::Cut,
        Action::Paste,
        Action::Duplicate,
        Action::SelectAll,
        Action::DeselectAll,
        Action::InvertSelection,
    ];
    for action in Action::ALL.iter().copied() {
        if typing && guarded.contains(&action) {
            continue;
        }
        if s.keybinds.matches(action, event) {
            s.perform(action, tx);
            return true;
        }
    }
    // Backspace alone goes to the enclosing folder, a habit the bindings don't cover.
    if matches!(event.key, Key::Backspace) && !mods.cmd && !mods.ctrl && !mods.alt {
        s.up();
        return true;
    }
    if matches!(event.key, Key::Escape) {
        if s.selection_len() > 1 {
            s.collapse_selection();
            if s.clipboard.as_ref().is_some_and(|held| held.cut) {
                s.clipboard = None;
            }
            return true;
        }
        if !s.search.text.is_empty() {
            s.search.clear();
            s.apply_filter();
            if s.clipboard.as_ref().is_some_and(|held| held.cut) {
                s.clipboard = None;
            }
            return true;
        }
    }
    if focus.is_some() && !listing {
        return false;
    }
    if matches!(event.key, Key::Delete) && !mods.cmd && !mods.ctrl && !mods.alt {
        if s.selection_len() > 0 {
            s.begin_trash();
            return true;
        }
        return false;
    }
    if s.typeahead_key(event, tx) {
        return true;
    }
    list_key(s, event, tx)
}

impl App {
    /// A plain letter with the rows in front selects the name it starts, as file lists do.
    pub fn typeahead_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let mods = event.mods;
        if let Key::Text(text) = &event.key
            && !text.is_empty()
            && !mods.cmd
            && !mods.ctrl
            && !mods.alt
            && self.typeahead_select(text, tx)
        {
            return true;
        }
        false
    }
}

/// The file viewport's keys. Rune sends a focused element's keys here before the app's own
/// handler, so a picker takes Escape and Return before the list can collapse a selection.
pub fn viewport_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.pick.is_some() {
        return s.pick_key(event, tx);
    }
    list_key(s, event, tx)
}

pub fn list_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    if matches!(event.key, Key::Escape) {
        if s.selection_len() > 1 {
            s.collapse_selection();
            if s.clipboard.as_ref().is_some_and(|held| held.cut) {
                s.clipboard = None;
            }
            return true;
        }
        return false;
    }
    if mods.cmd || mods.ctrl || mods.alt {
        return false;
    }
    // The grid walks by visual row — Up, Down and paging keep their column, while Left and
    // Right cross row edges — and the list walks by line. A page is the rows that fit the
    // viewport either way, at that layout's own row height.
    let grid = s.is_grid();
    let page = s.page_rows(if grid { GRID_ROW_HEIGHT } else { ROW_HEIGHT });
    match event.key {
        Key::Up if grid => s.move_selection_grid(-1, mods, tx),
        Key::Down if grid => s.move_selection_grid(1, mods, tx),
        Key::Left if grid => s.move_selection(-1, mods, tx),
        Key::Right if grid => s.move_selection(1, mods, tx),
        Key::PageUp if grid => s.move_selection_grid(-page, mods, tx),
        Key::PageDown if grid => s.move_selection_grid(page, mods, tx),
        Key::Up => s.move_selection(-1, mods, tx),
        Key::Down => s.move_selection(1, mods, tx),
        Key::PageUp => s.move_selection(-page, mods, tx),
        Key::PageDown => s.move_selection(page, mods, tx),
        Key::Home => s.select_edge(false, mods, tx),
        Key::End => s.select_edge(true, mods, tx),
        Key::Enter => {
            if s.listing.focused().is_none() || tx.key_repeat() {
                return false;
            }
            s.open_selected();
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use rune::{Key, KeyEvent, Mods};

    #[test]
    fn the_search_field_keeps_its_escape_and_enter() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.term.open_search();
        let mut tx = Tx::default();
        for key in [Key::Escape, Key::Enter] {
            let event = KeyEvent {
                key: key.clone(),
                mods: Mods::default(),
            };
            assert!(
                !on_key(&mut app, &event, &mut tx),
                "the focused search field handles {key:?}, not the app"
            );
            assert!(app.term.searching(), "the search stays open");
        }
    }
}
