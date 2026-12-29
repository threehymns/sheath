//! What the user does, encoded for the program: keys under the modes it set, the mouse when it
//! asked for it, and pastes wrapped the way it asked for. Every path writes to the PTY and lets
//! libghostty own the meaning.

use ghostty_vt::focus;
use ghostty_vt::key;
use ghostty_vt::mouse;
use ghostty_vt::terminal::Mode;
use rune::{Key, KeyEvent};

use super::Engine;

impl Engine {
    /// Encodes a key with the program's current modes and writes it, reusing one encoder event
    /// and one buffer: a keypress is a round trip through the kernel, so it should not also cost
    /// two allocations. The pane consumes the key either way.
    pub fn send_key(&mut self, event: &KeyEvent) -> bool {
        if matches!(event.key, Key::Modifier { .. }) {
            return true;
        }
        let Some(key) = glyph(&event.key) else {
            return false;
        };
        let encoded = self
            .key_event
            .set_action(key::Action::Press)
            .set_key(key)
            .set_mods(mods(event));
        match &event.key {
            Key::Text(text) => {
                encoded.set_utf8(Some(text.clone()));
            }
            _ => {
                encoded.set_utf8(None::<String>);
            }
        }
        if self.keys_stale {
            // Modes the program set (DECCKM, the kitty keyboard protocol) only change with
            // output, so the encoder reads them once per change rather than once per key.
            self.keys.set_options_from_terminal(&self.vt);
            self.keys_stale = false;
        }
        self.keybuf.clear();
        if self
            .keys
            .encode_to_vec(&self.key_event, &mut self.keybuf)
            .is_err()
        {
            self.keybuf.clear();
        }
        if !self.keybuf.is_empty() {
            // A key typed at the prompt is input since it began, as much as bytes written
            // through `write` are: Enter, arrows and control keys encode non-empty too, and
            // counting them declines a follow-up `cd` until the next prompt cycle — the safe
            // direction, since the screen's input cells only catch what echoes back marked.
            self.input_since_prompt = true;
            if let Some(writer) = self.writer.as_mut() {
                let _ = writer.write_all(&self.keybuf);
                let _ = writer.flush();
            }
        }
        true
    }

    /// Tells the program the pane gained or lost the keyboard, when it asked for focus events
    /// (mode 1004). Ghostty encodes those as CSI I and CSI O, and editors, `tmux` and `htop`
    /// repaint or dim themselves on them.
    pub fn report_focus(&mut self, gained: bool) {
        if !self.vt.mode(Mode::FOCUS_EVENT).unwrap_or(false) {
            return;
        }
        let event = if gained {
            focus::Event::Gained
        } else {
            focus::Event::Lost
        };
        let mut buf = [0u8; 8];
        if let Ok(len) = event.encode(&mut buf)
            && let Some(writer) = self.writer.as_mut()
        {
            let _ = writer.write_all(&buf[..len]);
            let _ = writer.flush();
        }
    }

    pub fn mouse(
        &mut self,
        action: mouse::Action,
        button: Option<mouse::Button>,
        at: (u16, u16),
        shift: bool,
    ) -> bool {
        self.prepare_mouse(action, button, at, shift);
        let buffers = &mut self.buffers;
        buffers.pointer_bytes.clear();
        if self
            .mouse
            .encode_to_vec(&buffers.pointer, &mut buffers.pointer_bytes)
            .is_err()
        {
            return false;
        }
        if buffers.pointer_bytes.is_empty() {
            return false;
        }
        if let Some(writer) = self.writer.as_mut() {
            let _ = writer.write_all(&buffers.pointer_bytes);
            let _ = writer.flush();
        }
        true
    }

    /// The encoded form of the same event, without writing it: what a test reads back. The
    /// pane's path writes those bytes straight from the buffer they were encoded into.
    pub fn encode_mouse(
        &mut self,
        action: mouse::Action,
        button: Option<mouse::Button>,
        at: (u16, u16),
        shift: bool,
    ) -> Vec<u8> {
        self.prepare_mouse(action, button, at, shift);
        let mut out = Vec::new();
        if self
            .mouse
            .encode_to_vec(&self.buffers.pointer, &mut out)
            .is_ok()
        {
            out
        } else {
            Vec::new()
        }
    }

    /// Patches the reused event with this gesture, and tells the encoder the modes and the grid
    /// it answers in: the setup the writing and encoding paths share.
    fn prepare_mouse(
        &mut self,
        action: mouse::Action,
        button: Option<mouse::Button>,
        at: (u16, u16),
        shift: bool,
    ) {
        // A cell in device pixels, which is the unit the encoder both places the pointer and
        // answers in: cell tracking modes divide it back out, and mode 1016 (SGR-Pixels) reports
        // it as it is, the way Ghostty does.
        let cell_px = (self.metrics.cell * self.metrics.scale).round().max(1.0) as u32;
        let line_px = (self.metrics.line * self.metrics.scale).round().max(1.0) as u32;
        // The event and its buffer are reused, as the key path reuses its own: a drag over a
        // program that tracks the mouse is one of these per cell the pointer crosses.
        self.buffers
            .pointer
            .set_action(action)
            .set_button(button)
            .set_position(mouse::Position {
                x: f32::from(at.0) * cell_px as f32,
                y: f32::from(at.1) * line_px as f32,
            })
            .set_mods(if shift {
                key::Mods::SHIFT
            } else {
                key::Mods::empty()
            });
        if self.mouse_stale {
            // Like the key encoder, the mouse encoder reads the terminal's tracking modes once
            // per output change instead of once per pointer event: a drag sends one event per
            // cell crossed.
            self.mouse.set_options_from_terminal(&self.vt);
            self.mouse_stale = false;
        }
        // The encoder drops a position outside the screen it was told about, and its default
        // screen is one cell: telling it the grid the pane draws is what makes a click past the
        // first cell reach the program at all. The screen size only moves on a resize, so the
        // encoder is told again only when it did.
        let size = (
            u32::from(self.cols).saturating_mul(cell_px),
            u32::from(self.rows).saturating_mul(line_px),
            cell_px,
            line_px,
        );
        if self.mouse_size != Some(size) {
            self.mouse.set_size(mouse::EncoderSize {
                screen_width: size.0,
                screen_height: size.1,
                cell_width: size.2,
                cell_height: size.3,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            });
            self.mouse_size = Some(size);
        }
    }

    pub fn paste(&mut self, text: &str) {
        let bracketed = self.vt.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 16];
        match ghostty_vt::paste::encode(&mut data, bracketed, &mut out) {
            Ok(len) => self.write(&out[..len]),
            Err(ghostty_vt::Error::OutOfSpace { required }) => {
                let mut out = vec![0u8; required];
                if let Ok(len) = ghostty_vt::paste::encode(&mut data, bracketed, &mut out) {
                    self.write(&out[..len]);
                }
            }
            Err(_) => {}
        }
    }
}

fn mods(event: &KeyEvent) -> key::Mods {
    let held = event.mods;
    let mut out = key::Mods::empty();
    if held.shift {
        out |= key::Mods::SHIFT;
    }
    if held.alt {
        out |= key::Mods::ALT;
    }
    if held.ctrl {
        out |= key::Mods::CTRL;
    }
    let logo = if cfg!(target_os = "macos") {
        held.cmd || held.logo
    } else {
        held.logo
    };
    if logo {
        out |= key::Mods::SUPER;
    }
    out
}

fn glyph(key: &Key) -> Option<key::Key> {
    use key::Key as G;
    Some(match key {
        Key::Text(text) => {
            let mut chars = text.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                // Multi-character text carries its content through `utf8` alone.
                return Some(G::Unidentified);
            }
            char_glyph(c)
        }
        Key::Command(c) => char_glyph(*c),
        Key::Enter => G::Enter,
        Key::Backspace => G::Backspace,
        Key::Delete => G::Delete,
        Key::Left => G::ArrowLeft,
        Key::Right => G::ArrowRight,
        Key::Up => G::ArrowUp,
        Key::Down => G::ArrowDown,
        Key::Home => G::Home,
        Key::End => G::End,
        Key::PageUp => G::PageUp,
        Key::PageDown => G::PageDown,
        Key::Insert => G::Insert,
        Key::PrintScreen => G::PrintScreen,
        Key::Escape => G::Escape,
        Key::Tab => G::Tab,
        Key::Function(n) => match n {
            1 => G::F1,
            2 => G::F2,
            3 => G::F3,
            4 => G::F4,
            5 => G::F5,
            6 => G::F6,
            7 => G::F7,
            8 => G::F8,
            9 => G::F9,
            10 => G::F10,
            11 => G::F11,
            12 => G::F12,
            13 => G::F13,
            14 => G::F14,
            15 => G::F15,
            16 => G::F16,
            17 => G::F17,
            18 => G::F18,
            19 => G::F19,
            20 => G::F20,
            21 => G::F21,
            22 => G::F22,
            23 => G::F23,
            24 => G::F24,
            25 => G::F25,
            _ => return None,
        },
        _ => return None,
    })
}

fn char_glyph(c: char) -> key::Key {
    use key::Key as G;
    match c.to_ascii_lowercase() {
        'a' => G::A,
        'b' => G::B,
        'c' => G::C,
        'd' => G::D,
        'e' => G::E,
        'f' => G::F,
        'g' => G::G,
        'h' => G::H,
        'i' => G::I,
        'j' => G::J,
        'k' => G::K,
        'l' => G::L,
        'm' => G::M,
        'n' => G::N,
        'o' => G::O,
        'p' => G::P,
        'q' => G::Q,
        'r' => G::R,
        's' => G::S,
        't' => G::T,
        'u' => G::U,
        'v' => G::V,
        'w' => G::W,
        'x' => G::X,
        'y' => G::Y,
        'z' => G::Z,
        '0' => G::Digit0,
        '1' => G::Digit1,
        '2' => G::Digit2,
        '3' => G::Digit3,
        '4' => G::Digit4,
        '5' => G::Digit5,
        '6' => G::Digit6,
        '7' => G::Digit7,
        '8' => G::Digit8,
        '9' => G::Digit9,
        ' ' => G::Space,
        '-' => G::Minus,
        '=' => G::Equal,
        ',' => G::Comma,
        '.' => G::Period,
        '/' => G::Slash,
        ';' => G::Semicolon,
        '\'' => G::Quote,
        '[' => G::BracketLeft,
        ']' => G::BracketRight,
        '\\' => G::Backslash,
        '`' => G::Backquote,
        _ => G::Unidentified,
    }
}

#[cfg(test)]
mod tests {
    use super::glyph;
    use ghostty_vt::key::Key as G;
    use rune::Key;

    #[test]
    fn insert_print_screen_and_the_extra_function_keys_encode() {
        assert_eq!(glyph(&Key::Insert), Some(G::Insert));
        assert_eq!(glyph(&Key::PrintScreen), Some(G::PrintScreen));
        assert_eq!(glyph(&Key::Function(13)), Some(G::F13));
        assert_eq!(glyph(&Key::Function(20)), Some(G::F20));
        assert_eq!(glyph(&Key::Function(25)), Some(G::F25));
        assert_eq!(glyph(&Key::Function(26)), None, "past F25 there is no key");
    }
}
