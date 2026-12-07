//! The picker's keys and the controls that end it: Escape cancels, Return accepts, the list
//! keys still walk the rows, and each sheet takes the first keys while it is open.

use super::Ask;
use crate::app::App;
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::path::Path;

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
        let pick = self.pick.as_mut().expect("a picker");
        match event.key {
            Key::Escape if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                pick.ask = Some(Ask::Cancel);
                pick.accept = None;
                true
            }
            Key::Enter if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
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
            let _ = super::STATUS.compare_exchange(
                -1,
                super::CANCELLED,
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
            );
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

    /// Asks the picker to cancel, for the Cancel button.
    pub fn ask_cancel(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Cancel);
            pick.accept = None;
        }
    }

    /// Sets the picker's title once, and carries out what a handler asked for.
    pub(crate) fn land_pick(&mut self, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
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
