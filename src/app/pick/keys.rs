//! The picker's keys and the controls that end it: Escape cancels, Return accepts, the list
//! keys still walk the rows, and each sheet takes the first keys while it is open.

use super::{Ask, CANCELLED, STATUS};
use crate::app::App;
use crate::keybinds::Action;
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::path::Path;
use std::sync::atomic::Ordering;

/// The browser commands a dialog still answers: choosing rows, showing a hidden entry and moving
/// through folders change what the picker shows, never anything on disk. Every other command
/// stays with the browser, because a picker makes no files and writes no state.
const VIEW_ACTIONS: [Action; 10] = [
    Action::SelectAll,
    Action::DeselectAll,
    Action::InvertSelection,
    Action::ToggleHidden,
    Action::Back,
    Action::Forward,
    Action::EnclosingFolder,
    Action::Refresh,
    Action::ToggleLayout,
    Action::ToggleInspector,
];

impl App {
    /// The picker's whole key handling: Escape cancels, Return accepts, and the list keys still
    /// move the selection. Every other command is left out, because a picker changes nothing.
    pub fn pick_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.pick.is_none() {
            return false;
        }
        // A sheet takes the first keys: Escape closes the one on screen before it cancels the
        // dialog. Only one of the two sheets is ever open.
        if self.pick_choice_key(event, tx) {
            return true;
        }
        if self.pick_menu_key(event, tx) {
            return true;
        }
        if self.pick_view_key(event, tx) {
            return true;
        }
        let search_typing = self.search.focused;
        // A letter typed with the rows in front selects the name it starts, as the browser
        // does: a row click must not cost the dialog its type-to-select, and the field then
        // mirrors the row the letters chose.
        if !search_typing
            && let Key::Text(text) = &event.key
            && !text.is_empty()
            && !event.mods.cmd
            && !event.mods.ctrl
            && !event.mods.alt
            && self.typeahead_select(text, tx)
        {
            return true;
        }
        let pick = self.pick.as_mut().expect("a picker");
        match event.key {
            Key::Escape if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                // The replace question closes before the dialog does: Escape backs out of the
                // question, and the next Escape cancels, as the desktop save dialogs answer.
                if pick.confirm.take().is_some() {
                    return true;
                }
                pick.ask = Some(Ask::Cancel);
                pick.accept = None;
                true
            }
            Key::Enter if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                // Return in the search field is the field's: looking for a name and pressing
                // Return must not answer the dialog with whatever was selected first.
                if search_typing {
                    return false;
                }
                // A held Return is one press: the replacement question it opens must not be
                // answered by the repeat that follows it.
                if tx.key_repeat() {
                    return true;
                }
                pick.ask = Some(Ask::Accept);
                pick.accept = None;
                true
            }
            Key::Backspace if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                self.up();
                true
            }
            _ => crate::app::list_key(self, event, tx),
        }
    }

    /// The browser's view shortcuts, which a dialog keeps: a set of rows is chosen from the
    /// keyboard, and a dotfile is shown and hidden, without either touching disk. The footer's
    /// own field takes Ctrl+A from the editor before it can select its text, so it asks this
    /// first; a field also owns the letters typed into it, so a chord bound to a bare key stays
    /// text there. True when the key was one of the shortcuts.
    pub fn pick_view_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.pick.is_none() {
            return false;
        }
        let searching = self.search.focused;
        let naming = self.pick.as_ref().is_some_and(|pick| pick.name.focused);
        let bare_text = !event.mods.cmd
            && !event.mods.ctrl
            && !event.mods.alt
            && matches!(event.key, Key::Text(_));
        let Some(action) = VIEW_ACTIONS.iter().copied().find(|action| {
            !(searching
                && matches!(
                    action,
                    Action::SelectAll | Action::DeselectAll | Action::InvertSelection
                ))
                && !(naming && bare_text)
                && self.keybinds.matches(*action, event)
        }) else {
            return false;
        };
        self.perform(action, tx);
        true
    }

    /// The filter sheet's keys: Up and Down walk it, Return picks the row it is on and Escape
    /// closes it. Every other key is kept while it is open, so no chord reaches the rows under
    /// the scrim and none edits the name field behind it.
    pub fn pick_menu_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if !pick.menu {
            return false;
        }
        if event.mods.cmd || event.mods.ctrl || event.mods.alt {
            return false;
        }
        let last = pick.filters.len();
        match event.key {
            Key::Escape => pick.menu = false,
            Key::Up => pick.menu_at = pick.menu_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.menu_at = (pick.menu_at + 1).min(last),
            Key::Home => pick.menu_at = 0,
            Key::End => pick.menu_at = last,
            Key::Enter => {
                pick.filter = pick.menu_at;
                pick.menu = false;
            }
            _ => return true,
        }
        // The rows live in a scroll area, so a highlight past the edge is scrolled into view.
        let row = format!("pick-filter-{}", pick.menu_at);
        tx.scroll_into_view_in("pick-menu-scroll", row);
        true
    }

    /// The combo sheet's keys: Up and Down walk its values, Return picks the row it is on and
    /// Escape closes it. Every other key is kept while it is open, as the filter sheet does.
    pub fn pick_choice_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        let Some(index) = pick.choice_menu else {
            return false;
        };
        if event.mods.cmd || event.mods.ctrl || event.mods.alt {
            return false;
        }
        let last = pick
            .choices
            .get(index)
            .map(|choice| choice.choice.values.len())
            .unwrap_or(0)
            .saturating_sub(1);
        match event.key {
            Key::Escape => pick.choice_menu = None,
            Key::Up => pick.choice_at = pick.choice_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.choice_at = (pick.choice_at + 1).min(last),
            Key::Home => pick.choice_at = 0,
            Key::End => pick.choice_at = last,
            Key::Enter => {
                if let Some(choice) = pick.choices.get_mut(index) {
                    choice.at = pick.choice_at;
                }
                pick.choice_menu = None;
            }
            _ => return true,
        }
        // The menu's rows live in a scroll area, so a highlight past the edge is scrolled in.
        let row = format!("pick-choice-{index}-{}", pick.choice_at);
        tx.scroll_into_view_in("pick-choice-scroll", row);
        true
    }

    /// Flips a check button; a combo is chosen from its sheet instead.
    pub fn toggle_pick_choice(&mut self, index: usize) {
        if let Some(choice) = self
            .pick
            .as_mut()
            .and_then(|pick| pick.choices.get_mut(index))
            && choice.choice.values.is_empty()
        {
            choice.at = 1 - choice.at.min(1);
        }
    }

    /// Opens the sheet that lists a combo's values, or closes it when it is already open.
    pub fn toggle_pick_choice_menu(&mut self, index: usize) {
        if let Some(pick) = &mut self.pick {
            // The two sheets are never open together: the footer has one row for each.
            pick.menu = false;
            pick.choice_menu = if pick.choice_menu == Some(index) {
                None
            } else {
                Some(index)
            };
            pick.choice_at = pick.choices.get(index).map(|choice| choice.at).unwrap_or(0);
        }
    }

    pub fn close_pick_choice_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.choice_menu = None;
        }
    }

    /// Picks one of a combo's values for the answer.
    pub fn choose_pick_choice_value(&mut self, index: usize, at: usize) {
        if let Some(pick) = &mut self.pick {
            if let Some(choice) = pick.choices.get_mut(index) {
                choice.at = at;
            }
            pick.choice_menu = None;
        }
    }

    /// Asks the picker to accept, for a button press or Enter: the field's answer is the choice.
    pub fn ask_accept(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Accept);
            pick.accept = None;
        }
    }

    /// Asks the picker to accept one file the user activated, even when the field holds a path
    /// typed before that press.
    pub fn ask_accept_path(&mut self, path: &Path) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Accept);
            pick.accept = Some(path.to_path_buf());
        }
    }

    /// The window closed without a decision: that is a cancellation, and a choice or failure
    /// already recorded stands.
    pub(crate) fn pick_closed(&mut self) {
        if self.pick.is_some() {
            let _ = STATUS.compare_exchange(-1, CANCELLED, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    /// The Save field's text, for the footer's input.
    pub fn pick_name(&mut self) -> &mut TextEdit {
        &mut self.pick.as_mut().expect("a picker field").name
    }

    pub fn toggle_pick_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            // A combo's sheet gives way to the filter sheet, as the filter sheet does to it.
            pick.choice_menu = None;
            pick.menu = !pick.menu;
            pick.menu_at = pick.filter.min(pick.filters.len());
        }
    }

    pub fn close_pick_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.menu = false;
        }
    }

    pub fn choose_pick_filter(&mut self, index: usize) {
        if let Some(pick) = &mut self.pick {
            pick.filter = index;
            pick.menu_at = index.min(pick.filters.len());
            pick.menu = false;
        }
    }

    /// Takes the replace question away without ending the dialog, so Escape can back out of the
    /// question and leave the save it was asking about in front of the user. True when a question
    /// was open.
    pub fn dismiss_pick_confirmation(&mut self) -> bool {
        self.pick
            .as_mut()
            .and_then(|pick| pick.confirm.take())
            .is_some()
    }

    /// Asks the picker to cancel, for the Cancel button.
    pub fn ask_cancel(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Cancel);
            pick.accept = None;
        }
    }

    /// Sets the picker's title once, and carries out what a handler asked for.
    pub(crate) fn land_pick(&mut self, tx: &mut Tx) -> bool {
        if self.pick.is_none() {
            return false;
        }
        // A row click or a keystroke after the replace question is another answer: the question
        // belongs to the name it asked about, not to every later one.
        self.forget_stale_pick_confirmation();
        let pick = self.pick.as_mut().expect("a picker");
        if let Some(title) = pick.needs_title() {
            tx.set_title(&title);
            // A request that names the window that asked comes up centred. On Linux the window
            // is also mapped as that window's transient child, set up before the app runs; on
            // the other platforms the centre of the screen is the closest it can come to it.
            if pick.parent_window.is_some() {
                tx.center_window();
            }
        }
        match pick.ask.take() {
            Some(Ask::Accept) => {
                self.pick_accept(tx);
                true
            }
            Some(Ask::Cancel) => {
                self.pick_cancel(tx);
                true
            }
            None => false,
        }
    }
}
