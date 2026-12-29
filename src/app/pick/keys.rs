//! The picker's keys and the controls that end it: Escape cancels, Return accepts, the list
//! keys still walk the rows, the completion panel takes the arrows and Tab, and each sheet takes
//! the first keys while it is open.

use super::{Ask, CANCELLED, STATUS};
use crate::app::App;
use crate::keybinds::Action;
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::path::Path;
use std::sync::atomic::Ordering;

/// The browser commands a dialog answers: choosing rows, showing a hidden entry, moving through
/// folders and making a folder to move into. Every other command stays with the browser, because
/// a picker writes nothing on disk beyond that one folder. This is the whole allowlist; a new
/// command that changes anything belongs here only after the dialog's answer accounts for it.
const PICK_ACTIONS: [Action; 11] = [
    Action::SelectAll,
    Action::DeselectAll,
    Action::InvertSelection,
    Action::ToggleHidden,
    Action::Back,
    Action::Forward,
    Action::EnclosingFolder,
    Action::Refresh,
    Action::NewFolder,
    Action::ToggleLayout,
    Action::ToggleInspector,
];

impl App {
    /// The picker's whole key handling: Escape cancels, Return accepts, the list keys still move
    /// the selection, and New Folder is the one command that writes. Every other command is left
    /// out, because a picker changes nothing else.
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
        // A sheet keeps every key while it is open: a chord with a modifier is not the sheet's,
        // but it is not the rows' either until the sheet closes.
        if self
            .pick
            .as_ref()
            .is_some_and(|pick| pick.menu || pick.choice_menu.is_some())
        {
            return true;
        }
        if self.pick_action_key(event, tx) {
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
                // The search field takes Escape before the dialog does: clearing it puts the
                // folder's rows back, and the next Escape cancels, as the browser answers.
                if self.search.focused && !self.search.text.is_empty() {
                    self.search.clear();
                    self.apply_filter();
                    return true;
                }
                pick.ask = Some(Ask::Cancel);
                pick.accept = None;
                true
            }
            Key::Enter if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                // Return in the search field is the field's: looking for a name and pressing
                // Return must not answer the dialog with whatever was selected first.
                if self.search.focused {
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

    /// The browser actions a dialog allows: a set of rows is chosen from the keyboard, a dotfile
    /// is shown and hidden, and New Folder makes the one change the dialog permits. The name
    /// field does not ask this: Ctrl+A there belongs to its editor, as it does in every text
    /// field. True when the key was one of them.
    pub fn pick_action_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.pick.is_none() {
            return false;
        }
        let searching = self.search.focused;
        let Some(action) = PICK_ACTIONS.iter().copied().find(|action| {
            !(searching
                && matches!(
                    action,
                    Action::SelectAll | Action::DeselectAll | Action::InvertSelection
                ))
                && self.keybinds.matches(*action, event)
        }) else {
            return false;
        };
        self.perform(action, tx);
        true
    }

    /// The completion panel's keys: Up and Down choose a name, Tab completes the highlighted one,
    /// and Return does the same once the keyboard has moved to a name rather than starting on
    /// the first. A plain Return is still the dialog's, so a finished path answers at once.
    pub fn pick_suggestion_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let (at, complete) = {
            let Some(pick) = &mut self.pick else {
                return false;
            };
            if !pick.suggestions_open() {
                return false;
            }
            if event.mods.cmd || event.mods.ctrl || event.mods.alt {
                return false;
            }
            let last = pick.suggestions.len().saturating_sub(1);
            let mut complete = false;
            let mut moved = false;
            match event.key {
                // The first arrow takes the row the panel shows; no row is filled until one
                // is chosen, so a plain Return is still the dialog's.
                Key::Up if !pick.suggestion_moved => {
                    pick.suggestion_at = last;
                    moved = true;
                }
                Key::Up => {
                    pick.suggestion_at = pick.suggestion_at.saturating_sub(1);
                    moved = true;
                }
                Key::Down if !pick.suggestion_moved => {
                    pick.suggestion_at = 0;
                    moved = true;
                }
                Key::Down => {
                    pick.suggestion_at = (pick.suggestion_at + 1).min(last);
                    moved = true;
                }
                Key::PageUp if !pick.suggestion_moved => {
                    pick.suggestion_at = 0;
                    moved = true;
                }
                Key::PageUp => {
                    pick.suggestion_at = pick.suggestion_at.saturating_sub(5);
                    moved = true;
                }
                Key::PageDown if !pick.suggestion_moved => {
                    pick.suggestion_at = last;
                    moved = true;
                }
                Key::PageDown => {
                    pick.suggestion_at = (pick.suggestion_at + 5).min(last);
                    moved = true;
                }
                Key::Home => {
                    pick.suggestion_at = 0;
                    moved = true;
                }
                Key::End => {
                    pick.suggestion_at = last;
                    moved = true;
                }
                // A backwards Tab completes the name before the one on screen, so the keyboard
                // can walk the list without leaving the field.
                Key::Tab if event.mods.shift => {
                    pick.suggestion_at = pick.suggestion_at.saturating_sub(1);
                    complete = true;
                }
                Key::Tab => complete = true,
                // A Return the keyboard has not moved to a row is the dialog's own submit: it
                // must fall through to the field, not be swallowed here doing nothing.
                Key::Enter if !pick.suggestion_moved => return false,
                Key::Enter => complete = true,
                _ => return false,
            }
            if moved {
                pick.suggestion_moved = true;
            }
            (pick.suggestion_at, complete)
        };
        if complete {
            return self.complete_pick_suggestion(None);
        }
        // The panel scrolls, so a highlight past its edge is brought into view.
        tx.scroll_into_view_in("pick-suggest-scroll", format!("pick-suggest-{at}"));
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
            Key::Tab if event.mods.shift => pick.menu_at = pick.menu_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.menu_at = (pick.menu_at + 1).min(last),
            Key::PageUp => pick.menu_at = pick.menu_at.saturating_sub(5),
            Key::PageDown => pick.menu_at = (pick.menu_at + 5).min(last),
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
        // The open index comes from picker state: a stale one closes its menu instead of
        // panicking on a choice list that no longer holds that entry.
        let Some(last) = pick
            .choices
            .get(index)
            .map(|choice| choice.choice.values.len().saturating_sub(1))
        else {
            pick.choice_menu = None;
            return true;
        };
        match event.key {
            Key::Escape => pick.choice_menu = None,
            Key::Up => pick.choice_at = pick.choice_at.saturating_sub(1),
            Key::Tab if event.mods.shift => pick.choice_at = pick.choice_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.choice_at = (pick.choice_at + 1).min(last),
            Key::PageUp => pick.choice_at = pick.choice_at.saturating_sub(5),
            Key::PageDown => pick.choice_at = (pick.choice_at + 5).min(last),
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
        // `on_close` routes every window close here: a browser window closing owes its
        // debounced session write before Rune's fast exit, and a picker keeps none.
        self.flush_session();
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

#[cfg(test)]
mod tests {
    use super::super::{Mode, Pick, Request};
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_stale_choice_menu_index_closes_itself_instead_of_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        let request = Request {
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
        };
        let mut pick = Pick::new(&request);
        pick.choice_menu = Some(0);
        app.pick = Some(pick);
        let event = KeyEvent {
            key: Key::Down,
            mods: rune::Mods::default(),
        };
        assert!(app.pick_choice_key(&event, &mut Tx::default()));
        assert_eq!(
            app.pick.as_ref().and_then(|pick| pick.choice_menu),
            None,
            "the stale menu closed instead of indexing past the choices"
        );
    }
}
