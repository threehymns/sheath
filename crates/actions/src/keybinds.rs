use std::collections::BTreeMap;

use rune::{Key, KeyEvent, PhysicalKeyCode, Shortcut, ShortcutError};

use crate::action::Action;
use crate::recorder::Recorder;

/// The chords an app's actions resolve to. The app defines the action type; this owns
/// defaults, conflicts, physical-key matching and the labels a menu or palette shows.
pub struct Keybinds<A: Action> {
    chords: BTreeMap<A, Shortcut>,
    defaults: BTreeMap<A, Shortcut>,
    rendered: BTreeMap<A, Rendered>,
}

struct Rendered {
    keycaps: Vec<String>,
    accelerator: String,
    menu_label: String,
}

impl<A: Action> Keybinds<A> {
    pub fn defaults() -> Keybinds<A> {
        let mut binds = Keybinds::unrendered_defaults();
        binds.rebuild_rendered();
        binds
    }

    /// The defaults with no rendered labels, for a caller that applies its own entries and
    /// renders once afterwards: rendering here would be thrown away by that caller's rebuild.
    fn unrendered_defaults() -> Keybinds<A> {
        let defaults = default_chords();
        Keybinds {
            chords: defaults.clone(),
            defaults,
            rendered: BTreeMap::new(),
        }
    }

    /// The defaults with `entries` applied: a chord overrides, `None` clears. A chord two
    /// actions claim goes to the first of them in declaration order (`A::ALL`); the later
    /// duplicates are dropped unbound, so loading a file cannot create the conflict `set`
    /// refuses.
    pub fn from_entries(entries: impl IntoIterator<Item = (A, Option<Shortcut>)>) -> Keybinds<A> {
        let mut binds = Keybinds::unrendered_defaults();
        for (action, chord) in entries {
            match chord {
                Some(chord) => {
                    binds.chords.insert(action, chord);
                }
                None => {
                    binds.chords.remove(&action);
                }
            }
        }
        let mut claimed: Vec<Shortcut> = Vec::new();
        for &action in A::ALL {
            if let Some(chord) = binds.chords.get(&action).cloned() {
                if claimed.contains(&chord) {
                    binds.chords.remove(&action);
                } else {
                    claimed.push(chord);
                }
            }
        }
        binds.rebuild_rendered();
        binds
    }

    pub fn chord(&self, action: A) -> Option<&Shortcut> {
        self.chords.get(&action)
    }

    pub fn recorders() -> BTreeMap<A, Recorder> {
        A::ALL
            .iter()
            .copied()
            .map(|action| (action, Recorder::default()))
            .collect()
    }

    pub fn accelerator(&self, action: A) -> String {
        self.rendered
            .get(&action)
            .map(|rendered| rendered.accelerator.clone())
            .unwrap_or_default()
    }

    pub fn keycaps(&self, action: A) -> Vec<String> {
        self.rendered
            .get(&action)
            .map(|rendered| rendered.keycaps.clone())
            .unwrap_or_default()
    }

    /// The cached keycaps as a slice, for callers that only read them (the palette tray):
    /// no allocation, unlike [`Self::keycaps`].
    pub fn keycaps_slice(&self, action: A) -> &[String] {
        self.rendered
            .get(&action)
            .map(|rendered| rendered.keycaps.as_slice())
            .unwrap_or(&[])
    }

    pub fn menu_label(&self, action: A) -> String {
        self.rendered
            .get(&action)
            .map(|rendered| rendered.menu_label.clone())
            .unwrap_or_default()
    }

    pub fn matches(&self, action: A, event: &KeyEvent) -> bool {
        self.chord(action)
            .is_some_and(|chord| matches(chord, event, action.ignores_shift()))
    }

    pub fn set(&mut self, action: A, shortcut: Option<&Shortcut>) -> Result<(), ShortcutError> {
        if let Some(chord) = shortcut
            && self
                .chords
                .iter()
                .any(|(other, bound)| *other != action && bound == chord)
        {
            return Err(ShortcutError::Conflict);
        }
        match shortcut {
            Some(chord) => {
                self.chords.insert(action, chord.clone());
            }
            None => {
                self.chords.remove(&action);
            }
        }
        self.refresh_rendered(action);
        Ok(())
    }

    pub fn is_custom(&self, action: A) -> bool {
        self.chords.get(&action) != self.defaults.get(&action)
    }

    /// Restores the default chord, unless another action holds it now: resetting must not
    /// silently steal a chord the way `set` refuses to.
    pub fn reset(&mut self, action: A) {
        match self.defaults.get(&action).cloned() {
            Some(chord) => {
                if self
                    .chords
                    .iter()
                    .any(|(other, bound)| *other != action && *bound == chord)
                {
                    return;
                }
                self.chords.insert(action, chord);
            }
            None => {
                self.chords.remove(&action);
            }
        };
        self.refresh_rendered(action);
    }

    fn refresh_rendered(&mut self, action: A) {
        match self.chords.get(&action) {
            Some(chord) => {
                self.rendered.insert(action, render(chord));
            }
            None => {
                self.rendered.remove(&action);
            }
        }
    }

    fn rebuild_rendered(&mut self) {
        self.rendered.clear();
        let actions: Vec<A> = self.chords.keys().copied().collect();
        for action in actions {
            self.refresh_rendered(action);
        }
    }
}

fn render(chord: &Shortcut) -> Rendered {
    let keycaps = chord.menu_keycaps();
    let separator = if cfg!(target_os = "macos") { "" } else { "+" };
    Rendered {
        menu_label: keycaps.join(separator),
        accelerator: chord.to_string(),
        keycaps,
    }
}

pub fn default_shortcut<A: Action>(action: A) -> Option<Shortcut> {
    let text = action.default_chord()?;
    match text.parse::<Shortcut>() {
        Ok(chord) => Some(chord),
        Err(_) => {
            debug_assert!(
                false,
                "{} has an invalid default chord: {text}",
                action.id()
            );
            None
        }
    }
}

fn default_chords<A: Action>() -> BTreeMap<A, Shortcut> {
    let mut chords = BTreeMap::new();
    for action in A::ALL.iter().copied() {
        if let Some(chord) = default_shortcut(action) {
            chords.insert(action, chord);
        }
    }
    chords
}

fn matches(chord: &Shortcut, event: &KeyEvent, ignore_shift: bool) -> bool {
    let want = chord.modifiers();
    let held = event.mods;
    let logo = cfg!(target_os = "macos") || want.logo == held.logo;
    if (want.shift != held.shift && !ignore_shift)
        || want.alt != held.alt
        || want.cmd != held.cmd
        || want.ctrl != held.ctrl
        || !logo
    {
        return false;
    }
    physical(&event.key, event.mods.shift) == Some(chord.physical_key())
}

// Rune matches accelerators by physical position, so the logical key an event carries is mapped
// back to it.
fn physical(key: &Key, shift: bool) -> Option<PhysicalKeyCode> {
    use PhysicalKeyCode as Code;
    Some(match key {
        Key::Command(c) => char_key(*c, shift)?,
        Key::Text(text) => {
            let mut chars = text.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            char_key(c, shift)?
        }
        Key::Enter => Code::Enter,
        Key::Backspace => Code::Backspace,
        Key::Delete => Code::Delete,
        Key::Left => Code::ArrowLeft,
        Key::Right => Code::ArrowRight,
        Key::Up => Code::ArrowUp,
        Key::Down => Code::ArrowDown,
        Key::Home => Code::Home,
        Key::End => Code::End,
        Key::PageUp => Code::PageUp,
        Key::PageDown => Code::PageDown,
        Key::Insert => Code::Insert,
        Key::PrintScreen => Code::PrintScreen,
        Key::Escape => Code::Escape,
        Key::Tab => Code::Tab,
        Key::Function(n) => function_key(*n)?,
        _ => return None,
    })
}

fn char_key(c: char, shift: bool) -> Option<PhysicalKeyCode> {
    use PhysicalKeyCode as Code;
    // A shifted glyph names the US key it is shifted from (`>` is Shift+Period, so the shipped
    // Shift+Ctrl+Period chord fires on the `>` the event carries). Only with Shift held: the
    // same glyph from another layer is not that key. The recorder needs no matching table: it
    // records the physical key and the held modifiers, which is this same pair.
    if shift {
        let shifted = match c {
            '!' => Code::Digit1,
            '@' => Code::Digit2,
            '#' => Code::Digit3,
            '$' => Code::Digit4,
            '%' => Code::Digit5,
            '^' => Code::Digit6,
            '&' => Code::Digit7,
            '*' => Code::Digit8,
            '(' => Code::Digit9,
            ')' => Code::Digit0,
            '_' => Code::Minus,
            '+' => Code::Equal,
            '{' => Code::BracketLeft,
            '}' => Code::BracketRight,
            '|' => Code::Backslash,
            ':' => Code::Semicolon,
            '"' => Code::Quote,
            '<' => Code::Comma,
            '>' => Code::Period,
            '?' => Code::Slash,
            '~' => Code::Backquote,
            _ => return char_key_unshifted(c),
        };
        return Some(shifted);
    }
    char_key_unshifted(c)
}

fn char_key_unshifted(c: char) -> Option<PhysicalKeyCode> {
    use PhysicalKeyCode as Code;
    Some(match c.to_ascii_lowercase() {
        'a' => Code::KeyA,
        'b' => Code::KeyB,
        'c' => Code::KeyC,
        'd' => Code::KeyD,
        'e' => Code::KeyE,
        'f' => Code::KeyF,
        'g' => Code::KeyG,
        'h' => Code::KeyH,
        'i' => Code::KeyI,
        'j' => Code::KeyJ,
        'k' => Code::KeyK,
        'l' => Code::KeyL,
        'm' => Code::KeyM,
        'n' => Code::KeyN,
        'o' => Code::KeyO,
        'p' => Code::KeyP,
        'q' => Code::KeyQ,
        'r' => Code::KeyR,
        's' => Code::KeyS,
        't' => Code::KeyT,
        'u' => Code::KeyU,
        'v' => Code::KeyV,
        'w' => Code::KeyW,
        'x' => Code::KeyX,
        'y' => Code::KeyY,
        'z' => Code::KeyZ,
        '0' => Code::Digit0,
        '1' => Code::Digit1,
        '2' => Code::Digit2,
        '3' => Code::Digit3,
        '4' => Code::Digit4,
        '5' => Code::Digit5,
        '6' => Code::Digit6,
        '7' => Code::Digit7,
        '8' => Code::Digit8,
        '9' => Code::Digit9,
        '-' => Code::Minus,
        '=' => Code::Equal,
        ',' => Code::Comma,
        '.' => Code::Period,
        '/' => Code::Slash,
        ';' => Code::Semicolon,
        '\'' => Code::Quote,
        '[' => Code::BracketLeft,
        ']' => Code::BracketRight,
        '\\' => Code::Backslash,
        '`' => Code::Backquote,
        ' ' => Code::Space,
        // Glyphs only one common layout family produces, so each names that family's key
        // whatever layer (AltGr, Shift) produced it: `€` is AltGr+E and `µ` AltGr+M on the
        // German-style layouts, `£` is Shift+3 on the UK one, `¡`/`¿` are Shift+1/0 on the
        // Spanish one, and the yen key sits where US Backslash does on a Japanese board.
        // Glyphs whose key varies by layout (`§`, `°`, `±`, `©`, `®`, `¸`, `¼`, `½`, `¾`,
        // `«`, `»`) and composed or dead-key letters (`é`) stay unmapped rather than guessed:
        // a wrong guess would steal a chord on layouts the guess does not describe.
        '€' => Code::KeyE,
        '£' => Code::Digit3,
        '·' => Code::Digit3,
        '¥' => Code::Backslash,
        'µ' => Code::KeyM,
        '¶' => Code::KeyP,
        '²' => Code::Digit2,
        '³' => Code::Digit3,
        '¡' => Code::Digit1,
        '¿' => Code::Digit0,
        _ => return None,
    })
}

fn function_key(n: u8) -> Option<PhysicalKeyCode> {
    use PhysicalKeyCode as Code;
    Some(match n {
        1 => Code::F1,
        2 => Code::F2,
        3 => Code::F3,
        4 => Code::F4,
        5 => Code::F5,
        6 => Code::F6,
        7 => Code::F7,
        8 => Code::F8,
        9 => Code::F9,
        10 => Code::F10,
        11 => Code::F11,
        12 => Code::F12,
        13 => Code::F13,
        14 => Code::F14,
        15 => Code::F15,
        16 => Code::F16,
        17 => Code::F17,
        18 => Code::F18,
        19 => Code::F19,
        20 => Code::F20,
        21 => Code::F21,
        22 => Code::F22,
        23 => Code::F23,
        24 => Code::F24,
        25 => Code::F25,
        _ => return None,
    })
}
