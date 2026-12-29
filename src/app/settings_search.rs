//! The settings sidebar's search state and shortcuts.
//!
//! The query field lives at the top of the settings rail. While it holds non-whitespace
//! text, the tab list gives way to results and the field keeps the keyboard. Choosing a
//! result switches tabs without clearing the query, then scrolls, focuses and briefly
//! highlights the target. A dirty rule draft still refuses a jump to another tab.

use std::time::Duration;

use rune::{Key, KeyEvent, TextEdit, Tx};

use super::scrolling::SEARCH_WAKE;
use super::{App, SettingsTab};
use crate::settings_search::{self, SettingsSearchHit, SettingsTarget};

/// Two 650 ms pulses, as a quick locate cue on the page element a result opened.
const FLASH_SECONDS: f64 = 1.3;
const FLASH_PULSE_SECONDS: f64 = 0.65;

/// A chosen result waiting one poll before it scrolls, focuses and pulses its page element.
struct PendingReveal {
    target: SettingsTarget,
    /// The chosen rule when a rule was picked, so a rule list reloaded before the reveal
    /// lands still resolves to that rule, or to nothing when it is gone.
    rule: Option<RuleChoice>,
    wait: u8,
}

/// A chosen rule as a jump or a highlighted result remembers it: where it sat, and the
/// rule itself as KDL so duplicate-named rules stay apart. The row key cannot tell them
/// apart for long: it numbers same-named rules by place, so a reload hands the chosen key
/// to whichever copy slides into that place.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RuleChoice {
    index: usize,
    body: String,
}

/// The highlighted result, remembered by what it opens rather than its rank in the list.
/// A config reload can reorder tied results; a rank would stay put and point at another
/// target. A rule carries its content as well, so a rule that moved, shares a name with
/// another rule, or is gone is still told apart.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectedResult {
    target: SettingsTarget,
    rule: Option<RuleChoice>,
}

#[derive(Default)]
pub struct SettingsSearch {
    pub query: TextEdit,
    /// Whether the desktop behind this window draws a material, as the last view found it;
    /// the catalog offers the window material choice only where the row is on the page.
    pub material_supported: std::cell::Cell<bool>,
    selected: Option<SelectedResult>,
    target: Option<SettingsTarget>,
    reveal: Option<PendingReveal>,
    flash_started: Option<f64>,
    now: f64,
}

impl SettingsSearch {
    pub fn new() -> SettingsSearch {
        SettingsSearch::default()
    }

    pub fn query_text(&self) -> &str {
        &self.query.text
    }

    pub fn has_query(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    pub fn pulse(&self, target: SettingsTarget) -> Option<f32> {
        if self.target != Some(target) {
            return None;
        }
        let started = self.flash_started?;
        let elapsed = self.now - started;
        if !(0.0..FLASH_SECONDS).contains(&elapsed) {
            return None;
        }
        let phase = (elapsed % FLASH_PULSE_SECONDS) / FLASH_PULSE_SECONDS;
        let strength = (std::f32::consts::PI * phase as f32).sin();
        (strength > 0.01).then_some(strength)
    }

    /// Whether the target's landing pulse is running, including the brief troughs
    /// between its two beats.
    pub fn flashing(&self, target: SettingsTarget) -> bool {
        if self.target != Some(target) {
            return false;
        }
        self.flash_started.is_some_and(|started| {
            let elapsed = self.now - started;
            (0.0..FLASH_SECONDS).contains(&elapsed)
        })
    }

    pub(super) fn reset(&mut self) {
        self.query.clear();
        self.query.focused = false;
        self.selected = None;
        self.target = None;
        self.reveal = None;
        self.flash_started = None;
    }

    /// Drops a pulse on a rule. A rule target names a place in the rule list, so a reload
    /// that adds, removes or reorders rules would move the pulse to another rule.
    pub(super) fn clear_rule_pulse(&mut self) {
        if matches!(self.target, Some(SettingsTarget::Rule(_))) {
            self.target = None;
            self.flash_started = None;
        }
    }
}

impl App {
    pub fn settings_search_hits(&self) -> Vec<SettingsSearchHit> {
        settings_search::search_on(
            self.settings_search.query_text(),
            &self.keybinds,
            &self.rules,
            cfg!(target_arch = "wasm32"),
            self.settings_search.material_supported.get(),
        )
    }

    /// The rank of the highlighted result in `hits`, or None when no result is
    /// highlighted: the query is empty, or a reload removed the highlighted rule.
    pub fn settings_search_selected(&self, hits: &[SettingsSearchHit]) -> Option<usize> {
        let selected = self.settings_search.selected.as_ref()?;
        let target = match &selected.rule {
            Some(rule) => SettingsTarget::Rule(self.rule_at(rule)?),
            None => selected.target,
        };
        hits.iter().position(|hit| hit.target == target)
    }

    /// Highlights the result that opens `target`, remembered by the target rather than
    /// its rank so a reload keeps the highlight on it or drops it.
    pub fn select_settings_result(&mut self, target: SettingsTarget) {
        let rule = self.rule_choice(target);
        self.settings_search.selected = Some(SelectedResult { target, rule });
    }

    /// Highlights the first result of the current query, if there is one.
    fn select_first_settings_result(&mut self) {
        let target = self.settings_search_hits().first().map(|hit| hit.target);
        match target {
            Some(target) => self.select_settings_result(target),
            None => self.settings_search.selected = None,
        }
    }

    /// Keeps the highlighted result on its target after the rule list changes, or clears
    /// the highlight when that target is gone or cannot be told from another rule.
    pub(super) fn reconcile_settings_selection(&mut self) {
        if self.settings_search.selected.is_none() {
            return;
        }
        let hits = self.settings_search_hits();
        match self.settings_search_selected(&hits) {
            Some(index) => {
                let target = hits[index].target;
                self.select_settings_result(target);
            }
            None => self.settings_search.selected = None,
        }
    }

    fn rule_choice(&self, target: SettingsTarget) -> Option<RuleChoice> {
        match target {
            SettingsTarget::Rule(index) => self.rules.rules.get(index).map(|rule| RuleChoice {
                index,
                body: rule.to_kdl(),
            }),
            _ => None,
        }
    }

    pub fn reset_settings_search(&mut self) {
        self.settings_search.reset();
    }

    pub fn settings_search_changed(&mut self, tx: &mut Tx) {
        // The edited query replaces the chosen result, so a jump still owed to the old
        // query must not land.
        self.settings_search.reveal = None;
        self.select_first_settings_result();
        tx.scroll_to_y("settings-search-scroll", 0.0);
    }

    pub fn clear_settings_query(&mut self) {
        self.settings_search.query.clear();
        self.settings_search.query.focused = true;
        self.settings_search.selected = None;
        self.settings_search.reveal = None;
    }

    pub fn clear_settings_search(&mut self, tx: &mut Tx) {
        self.clear_settings_query();
        self.focus_settings_search(tx);
        tx.scroll_to_y("settings-search-scroll", 0.0);
    }

    pub fn focus_settings_search(&mut self, tx: &mut Tx) {
        let edit = &mut self.settings_search.query;
        edit.focused = true;
        if !edit.text.is_empty() {
            edit.anchor = 0;
            edit.focus = edit.text.len();
        }
        tx.focus("settings-search", true);
    }

    fn move_settings_search_selection(&mut self, delta: isize, tx: &mut Tx) {
        let hits = self.settings_search_hits();
        if hits.is_empty() {
            return;
        }
        let len = hits.len();
        let next = match self.settings_search_selected(&hits) {
            Some(current) => (current as isize + delta).rem_euclid(len as isize) as usize,
            // The highlight was cleared: Down starts at the first result and Up at the last.
            None if delta < 0 => len - 1,
            None => 0,
        };
        let target = hits[next].target;
        self.select_settings_result(target);
        tx.scroll_into_view_in("settings-search-scroll", target.row_key());
    }

    /// Opens a result's page and target. Returns false when a dirty rule draft guards
    /// another tab, or the target is gone; the query stays as it was either way.
    pub fn open_settings_result(&mut self, target: SettingsTarget) -> bool {
        if self.settings.is_none() {
            return false;
        }
        if let SettingsTarget::Rule(index) = target
            && index >= self.rules.rules.len()
        {
            return false;
        }
        // A dirty rule draft is not dropped by a search jump to another tab, just as a tab
        // press refuses it: the results stay up so another target can be tried.
        if target.tab() != SettingsTab::Rules && self.rule_edit_dirty() {
            return false;
        }
        // A clean rule form closes for the jump, so a rule target is a row again.
        if self.rule_edit.as_ref().is_some_and(|edit| !edit.dirty()) {
            self.close_rule_edit();
        }
        self.open_tab(target.tab());
        let rule = self.rule_choice(target);
        self.settings_search.target = None;
        self.settings_search.flash_started = None;
        self.settings_search.reveal = Some(PendingReveal {
            target,
            rule,
            wait: 1,
        });
        true
    }

    /// The query field's own key handler: navigation, activation and clearing.
    pub fn settings_search_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.key == Key::Escape {
            if !self.settings_search.query.text.is_empty() {
                self.clear_settings_search(tx);
                return true;
            }
            // Let a held Escape's repeats die here rather than closing the settings after
            // the press that cleared the query.
            return tx.key_repeat();
        }
        if !self.settings_search.has_query() {
            return false;
        }
        match event.key {
            Key::Down => {
                self.move_settings_search_selection(1, tx);
                true
            }
            Key::Up => {
                self.move_settings_search_selection(-1, tx);
                true
            }
            Key::Enter => {
                if !tx.key_repeat() {
                    let hits = self.settings_search_hits();
                    if let Some(index) = self.settings_search_selected(&hits) {
                        let target = hits[index].target;
                        self.select_settings_result(target);
                        self.open_settings_result(target);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Window-level keys while the settings dialog is open: Cmd/Ctrl+F and `/` focus the
    /// field, and Escape clears a query (or closes the dialog when it is empty).
    pub fn settings_window_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if is_find_shortcut(event) {
            self.focus_settings_search(tx);
            return true;
        }
        if is_slash(event) && !tx.text_focused() {
            self.focus_settings_search(tx);
            return true;
        }
        if event.key == Key::Escape {
            if !self.settings_search.query.text.is_empty() {
                self.clear_settings_search(tx);
                return true;
            }
            if tx.key_repeat() {
                return true;
            }
            if self.rule_edit.is_none() {
                self.dismiss_settings();
                return true;
            }
        }
        false
    }

    pub(super) fn poll_settings_search(&mut self, t: f64, tx: &mut Tx) -> bool {
        self.settings_search.now = t;
        if self.settings.is_none() {
            tx.cancel_wake(SEARCH_WAKE);
            return false;
        }
        let mut redraw = false;
        if let Some(pending) = self.settings_search.reveal.take() {
            if pending.wait == 0 {
                let target = match pending.target {
                    SettingsTarget::Rule(_) => pending
                        .rule
                        .as_ref()
                        .and_then(|rule| self.rule_at(rule))
                        .map(SettingsTarget::Rule),
                    target => Some(target),
                };
                if let Some(target) = target {
                    // A rule open in its editor replaces the row; land on the editor instead.
                    let editor_index = match target {
                        SettingsTarget::Rule(index)
                            if self
                                .rule_edit
                                .as_ref()
                                .is_some_and(|edit| !edit.new && edit.index == index) =>
                        {
                            Some(index)
                        }
                        _ => None,
                    };
                    let key = editor_index
                        .map(|index| format!("rule-editor-{index}"))
                        .unwrap_or_else(|| target.dom_key(&self.rules));
                    if !key.is_empty() {
                        match target {
                            SettingsTarget::FolderRules | SettingsTarget::EntryRules => {
                                tx.scroll_key_to(key, 12.0);
                            }
                            _ => {
                                tx.scroll_center_unless_visible_in("settings-scroll", key);
                            }
                        }
                    }
                    let focus = editor_index
                        .map(|_| "rule-field-name".to_owned())
                        .unwrap_or_else(|| target.focus_key(&self.rules));
                    if !focus.is_empty() {
                        tx.focus(focus, true);
                    }
                    self.settings_search.target = Some(target);
                    self.settings_search.flash_started = Some(t);
                    redraw = true;
                }
            } else {
                self.settings_search.reveal = Some(PendingReveal {
                    wait: pending.wait - 1,
                    ..pending
                });
                redraw = true;
            }
        }
        if let Some(started) = self.settings_search.flash_started {
            if t - started >= FLASH_SECONDS {
                self.settings_search.flash_started = None;
                self.settings_search.target = None;
                tx.cancel_wake(SEARCH_WAKE);
                redraw = true;
            } else {
                tx.wake_after_key(SEARCH_WAKE, Duration::from_millis(16));
                redraw = true;
            }
        }
        redraw
    }

    /// The index of the rule a remembered choice points at. A rule still at its old place
    /// with the same content resolves there, identical neighbours included. Otherwise one
    /// rule with that content must remain: several copies cannot be told apart, so none is
    /// picked in place of a rule that is gone.
    fn rule_at(&self, choice: &RuleChoice) -> Option<usize> {
        let rules = &self.rules.rules;
        if rules
            .get(choice.index)
            .is_some_and(|rule| rule.to_kdl() == choice.body)
        {
            return Some(choice.index);
        }
        let mut rules = rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.to_kdl() == choice.body)
            .map(|(index, _)| index);
        let index = rules.next()?;
        rules.next().is_none().then_some(index)
    }
}

fn is_find_shortcut(event: &KeyEvent) -> bool {
    let mods = event.mods;
    if mods.alt || mods.shift || !(mods.cmd || mods.ctrl) {
        return false;
    }
    event.is_command('f') || matches!(&event.key, Key::Text(text) if text.eq_ignore_ascii_case("f"))
}

fn is_slash(event: &KeyEvent) -> bool {
    let mods = event.mods;
    !mods.cmd && !mods.ctrl && !mods.alt && matches!(&event.key, Key::Text(text) if text == "/")
}
