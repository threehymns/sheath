//! Avar's commands. The enum and its metadata live in one declaration; `Window::run` is the
//! exhaustive match that decides what each one does.

use actions::Keybinds;
use rune::{Icon, KeyEvent};
use rune_kit::{Kit, glyphs};
use rune_theme_opencode as theme;

use crate::icons;

actions::declare_actions! {
    pub enum Action {
        CommandBar = "command-bar", "Command Bar", chord("ctrl+p", "ctrl+p"),
        OpenSettings = "open-settings", "Settings", chord("ctrl+comma", "super+comma"),
        NewTab = "new-tab", "New Tab", chord("ctrl+shift+t", "super+t"),
        CloseTab = "close-tab", "Close Tab", chord("ctrl+shift+x", "shift+super+w"),
        NextTab = "next-tab", "Next Tab", chord("ctrl+tab", "ctrl+tab"),
        PrevTab = "prev-tab", "Previous Tab", chord("ctrl+shift+tab", "ctrl+shift+tab"),
        SplitRight = "split-right", "Split Right", chord("ctrl+shift+d", "super+d"),
        SplitDown = "split-down", "Split Down", chord("ctrl+shift+e", "shift+super+d"),
        ZoomPane = "zoom-pane", "Zoom Pane", chord("ctrl+shift+z", "super+e"),
        BalancePanes = "balance-panes", "Balance Panes", chord("ctrl+alt+0", "ctrl+alt+0"),
        ClosePane = "close-pane", "Close Pane", chord("ctrl+shift+w", "super+w"),
        FocusLeft = "focus-left", "Focus Pane Left", chord("ctrl+alt+left", "ctrl+alt+left"),
        FocusRight = "focus-right", "Focus Pane Right", chord("ctrl+alt+right", "ctrl+alt+right"),
        FocusUp = "focus-up", "Focus Pane Up", chord("ctrl+alt+up", "ctrl+alt+up"),
        FocusDown = "focus-down", "Focus Pane Down", chord("ctrl+alt+down", "ctrl+alt+down"),
        ResizeLeft = "resize-left", "Resize Pane Left", chord("ctrl+alt+shift+left", "ctrl+alt+shift+left"),
        ResizeRight = "resize-right", "Resize Pane Right", chord("ctrl+alt+shift+right", "ctrl+alt+shift+right"),
        ResizeUp = "resize-up", "Resize Pane Up", chord("ctrl+alt+shift+up", "ctrl+alt+shift+up"),
        ResizeDown = "resize-down", "Resize Pane Down", chord("ctrl+alt+shift+down", "ctrl+alt+shift+down"),
        Copy = "copy", "Copy", chord("shift+ctrl+c", "shift+super+c"),
        Paste = "paste", "Paste", chord("shift+ctrl+v", "shift+super+v"),
        SelectAll = "select-all", "Select All", chord("shift+ctrl+a", "shift+super+a"),
    }

    impl {
        /// The command bar lists the commands; it does not list itself.
        fn in_palette(self) -> bool {
            self != Action::CommandBar
        }

        /// The palette is the same chord whether the user reaches for it with a capital letter.
        fn ignores_shift(self) -> bool {
            self == Action::CommandBar
        }
    }
}

impl Action {
    pub fn icon(self, _k: &Kit) -> &'static Icon {
        match self {
            Action::CommandBar => &glyphs::KEYBOARD,
            Action::OpenSettings => &theme::icons::SETTINGS_GEAR,
            Action::NewTab => &icons::PLUS,
            Action::CloseTab => &glyphs::CLOSE,
            Action::NextTab => &glyphs::ARROW_RIGHT,
            Action::PrevTab => &icons::ARROW_LEFT,
            Action::SplitRight => &icons::SPLIT_RIGHT,
            Action::SplitDown => &icons::SPLIT_DOWN,
            Action::ZoomPane => &icons::ZOOM,
            Action::BalancePanes => &icons::BALANCE,
            Action::ClosePane => &glyphs::CLOSE,
            Action::FocusLeft => &icons::ARROW_LEFT,
            Action::FocusRight => &glyphs::ARROW_RIGHT,
            Action::FocusUp => &icons::ARROW_UP,
            Action::FocusDown => &icons::ARROW_DOWN,
            Action::ResizeLeft => &icons::ARROW_LEFT,
            Action::ResizeRight => &glyphs::ARROW_RIGHT,
            Action::ResizeUp => &icons::ARROW_UP,
            Action::ResizeDown => &icons::ARROW_DOWN,
            Action::Copy => &theme::icons::COPY,
            Action::Paste => &icons::CLIPBOARD,
            Action::SelectAll => &icons::CHECK_SQUARE,
        }
    }

    /// Whether the chord is the focused pane's own: copy, paste and select-all act on the pane's
    /// selection and clipboard, so while a pane has the keyboard they are checked before the
    /// shell sees the key — the way Sheath checks its terminal's chords upfront — instead of
    /// being typed into the PTY. Which physical chord that is stays the keybinds' decision.
    pub fn pane_chord(self) -> bool {
        match self {
            Action::Copy | Action::Paste | Action::SelectAll => true,
            Action::CommandBar
            | Action::OpenSettings
            | Action::NewTab
            | Action::CloseTab
            | Action::NextTab
            | Action::PrevTab
            | Action::SplitRight
            | Action::SplitDown
            | Action::ZoomPane
            | Action::BalancePanes
            | Action::ClosePane
            | Action::FocusLeft
            | Action::FocusRight
            | Action::FocusUp
            | Action::FocusDown
            | Action::ResizeLeft
            | Action::ResizeRight
            | Action::ResizeUp
            | Action::ResizeDown => false,
        }
    }

    /// Whether the chord is one of the window's own, reaching it while a shell has the keyboard
    /// as a window command. Pane chords reach the window too then, but as pane commands:
    /// [`routed_action`] checks them first.
    pub fn window_chord(self) -> bool {
        match self {
            Action::Copy | Action::Paste | Action::SelectAll => false,
            Action::CommandBar
            | Action::OpenSettings
            | Action::NewTab
            | Action::CloseTab
            | Action::NextTab
            | Action::PrevTab
            | Action::SplitRight
            | Action::SplitDown
            | Action::ZoomPane
            | Action::BalancePanes
            | Action::ClosePane
            | Action::FocusLeft
            | Action::FocusRight
            | Action::FocusUp
            | Action::FocusDown
            | Action::ResizeLeft
            | Action::ResizeRight
            | Action::ResizeUp
            | Action::ResizeDown => true,
        }
    }
}

/// The action a key event routes to, or `None` when the key is the shell's to type. This is the
/// whole of `on_key`'s routing decision, factored out so it can be tested without a window:
/// while a pane has the keyboard (`typing`) the pane's own bound chords are checked first, then
/// the window's own, and everything else falls through to the PTY. Matching always goes through
/// `binds`, so a rebound copy chord intercepts and the default platform chord stops doing so.
/// When no pane has the keyboard every action routes, pane chords included.
pub(crate) fn routed_action(
    binds: &Keybinds<Action>,
    typing: bool,
    event: &KeyEvent,
) -> Option<Action> {
    if typing {
        for action in Action::ALL
            .iter()
            .copied()
            .filter(|action| action.pane_chord())
        {
            if binds.matches(action, event) {
                return Some(action);
            }
        }
    }
    Action::ALL
        .iter()
        .copied()
        .filter(|action| !typing || action.window_chord())
        .find(|action| binds.matches(*action, event))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Key, Mods, Shortcut};

    /// The event a press of `action`'s bound chord produces: its letter under its modifiers.
    fn press(binds: &Keybinds<Action>, action: Action, key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: binds
                .chord(action)
                .expect("the action is bound")
                .modifiers(),
        }
    }

    #[test]
    fn pane_chords_route_locally_while_a_shell_is_typing() {
        let binds = Keybinds::<Action>::defaults();
        for (action, key) in [
            (Action::Copy, Key::Command('c')),
            (Action::Paste, Key::Command('v')),
            (Action::SelectAll, Key::Command('a')),
        ] {
            assert!(action.pane_chord() && !action.window_chord(), "{action:?}");
            let event = press(&binds, action, key);
            assert_eq!(
                routed_action(&binds, true, &event),
                Some(action),
                "{action:?} while typing: handled locally, not typed into the PTY"
            );
            assert_eq!(
                routed_action(&binds, false, &event),
                Some(action),
                "{action:?} unfocused still runs"
            );
        }
    }

    #[test]
    fn typing_keeps_window_chords_and_the_shells_own_keys() {
        let binds = Keybinds::<Action>::defaults();
        let new_tab = press(&binds, Action::NewTab, Key::Command('t'));
        assert_eq!(
            routed_action(&binds, true, &new_tab),
            Some(Action::NewTab),
            "a window chord still reaches the window while typing"
        );

        // A bare Ctrl-C is the shell's interrupt, and a plain letter is typed text: neither is
        // a copy chord (the defaults ask for Shift with the platform command key), so both
        // fall through to the pane.
        let interrupt = KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        };
        assert_eq!(routed_action(&binds, true, &interrupt), None);
        let plain = KeyEvent {
            key: Key::Text("c".to_owned()),
            mods: Mods::default(),
        };
        assert_eq!(routed_action(&binds, true, &plain), None);
    }

    #[test]
    fn a_rebound_pane_chord_routes_and_the_old_default_does_not() {
        let mut binds = Keybinds::<Action>::defaults();
        let old_default = press(&binds, Action::Copy, Key::Command('c'));
        let custom: Shortcut = "ctrl+alt+c".parse().expect("the custom chord parses");
        binds
            .set(Action::Copy, Some(&custom))
            .expect("the custom chord is free");
        let rebound = press(&binds, Action::Copy, Key::Command('c'));
        assert_eq!(
            routed_action(&binds, true, &rebound),
            Some(Action::Copy),
            "routing follows the binding, not a hardcoded letter"
        );
        assert_eq!(
            routed_action(&binds, true, &old_default),
            None,
            "the replaced default chord goes back to the shell"
        );
    }
}
