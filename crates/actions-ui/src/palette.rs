use actions::{Action, Keybinds};
use rune::{
    Color, Cursor, DragAutoScroll, El, GrowthSpec, Icon, Key, KeyEvent, ScrollSpec, Spring,
    TextEdit, Tx, col, el, icon, row, text,
};
use rune_kit::{Kit, TextInput, scrim};
use std::borrow::Cow;

use crate::keycaps::{KeySize, tray};

pub const ROW_HEIGHT: f32 = 32.0;
pub const ROW_GAP: f32 = 1.0;
// Rows kept between the highlight and the edge it scrolls to.
pub const CLEARANCE_ROWS: f32 = 3.0;

/// The command bar's own state: what is typed and which row is highlighted. The host stores it
/// while the bar is open and drops it when it closes.
pub struct Palette {
    pub query: TextEdit,
    pub selected: usize,
}

impl Palette {
    pub fn open() -> Palette {
        let mut query = TextEdit::new("");
        query.focused = true;
        Palette { query, selected: 0 }
    }

    pub fn actions<A: Action>(&self) -> Vec<A> {
        actions::matching(&self.query.text)
    }

    pub fn requery(&mut self, tx: &mut Tx) {
        self.selected = 0;
        tx.scroll_to_y("command-scroll", 0.0);
    }

    pub fn move_by<A: Action>(&mut self, delta: isize, tx: &mut Tx) {
        let actions = self.actions::<A>();
        if actions.is_empty() {
            self.requery(tx);
            return;
        }
        let last = actions.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
        let action = actions[self.selected];
        tx.scroll_into_view(format!("command-{}", action.id()));
    }
}

/// What the command bar needs from the app: the state it stores, the chords, and what a chosen
/// command does. The crate decides nothing about whether a command can run.
pub trait PaletteHost<A: Action>: Sized {
    /// The palette the host stores while the bar is open. Called only while the bar is being
    /// drawn, so a host may treat a missing palette as a broken invariant.
    fn palette(&self) -> &Palette;
    fn palette_mut(&mut self) -> &mut Palette;
    fn keybinds(&self) -> &Keybinds<A>;
    /// The action that opens the palette, so the same chord closes it.
    fn palette_action(&self) -> A;
    fn palette_enabled(&self, action: A) -> bool;
    fn palette_run(&mut self, action: A, tx: &mut Tx);
    fn palette_close(&mut self);

    fn palette_edit(&mut self) -> &mut TextEdit {
        &mut self.palette_mut().query
    }

    fn palette_actions(&self) -> Vec<A> {
        self.palette().actions()
    }

    fn palette_requery(&mut self, tx: &mut Tx) {
        self.palette_mut().requery(tx);
    }

    fn palette_move(&mut self, delta: isize, tx: &mut Tx) {
        self.palette_mut().move_by::<A>(delta, tx);
    }

    fn palette_submit(&mut self, tx: &mut Tx) {
        let actions = self.palette_actions();
        let selected = self.palette().selected;
        let Some(action) = actions.get(selected).copied() else {
            return;
        };
        // A disabled row does nothing on a click, so it does nothing on Return either: the
        // bar stays open for another pick instead of closing on a command that will not run.
        if !self.palette_enabled(action) {
            return;
        }
        self.palette_close();
        self.palette_run(action, tx);
    }

    /// Escape and the palette chord close it; Up, Down and Return drive it. Anything else is
    /// left for the field to type.
    fn palette_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if matches!(event.key, Key::Escape) {
            self.palette_close();
            return true;
        }
        let opens = self.palette_action();
        if self.keybinds().matches(opens, event) && !tx.key_repeat() {
            self.palette_close();
            return true;
        }
        if event.mods.cmd || event.mods.ctrl || event.mods.alt {
            return false;
        }
        match event.key {
            Key::Down => self.palette_move(1, tx),
            Key::Up => self.palette_move(-1, tx),
            Key::Enter if !tx.key_repeat() => self.palette_submit(tx),
            _ => return false,
        }
        true
    }
}

/// The scrim and the panel, in the order they are pushed over the window.
pub fn layers<A: Action, H: PaletteHost<A> + 'static>(
    s: &H,
    k: &'static Kit,
    icon_of: fn(A, &Kit) -> &'static Icon,
) -> (El, El) {
    let palette = s.palette();
    let program: Vec<A> = palette.actions();
    let panel = if k.dark { k.c.bg_base } else { k.c.layer_02 };
    let field = TextInput::new(&palette.query)
        .placeholder("Type a command")
        // The field keeps the keyboard while the arrows move the highlight, so the
        // highlighted row is its active descendant: a screen reader follows the arrows
        // without the focus leaving the field.
        .active_descendant(
            program
                .get(palette.selected)
                .map(|action| format!("command-{}", action.id())),
        )
        .leading_icon(k.glyph.search)
        .width(None)
        .plain()
        .on_edit(|s: &mut H| s.palette_edit())
        .on_change(|s: &mut H, tx| s.palette_requery(tx))
        .on_submit(|s: &mut H, tx| s.palette_submit(tx))
        .on_key(|s: &mut H, event, tx| s.palette_key(event, tx))
        .build(k)
        .key("command-field");
    // Padding lives on the list, not on each row: margins on a `w_full` row would overflow it.
    let mut list = col()
        .key("command-list")
        .role("listbox")
        .label("Commands")
        .w_full()
        .px(6.0)
        .py(6.0);
    if program.is_empty() {
        list = list.child(
            row().key("command-none").px(12.0).py(14.0).child(
                text("No commands match")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            ),
        );
    } else {
        // The rows are virtual: the panel shows about eleven at a time (the scroll viewport
        // caps the list at 380pt), so building and laying out every filtered action on
        // every keystroke paid for rows nobody sees. Only the mounted window builds;
        // `scroll_into_view` still reaches any row by its key, which is what the arrow keys
        // drive. The estimate is the plain row height: Rune adds the container gap to the
        // stride itself (extent + gap), so including `ROW_GAP` here would count it twice.
        // The overscan is pinned small because the default (two viewports a side)
        // would mount this whole short list anyway. The version is the query, the only
        // input that rekeys the rows: an unchanged query skips the per-row key calls while
        // the builders still read the live selection and enabled state.
        let keys = program.clone();
        let rows = program.clone();
        let window = col()
            .key("command-rows")
            .role("presentation")
            .w_full()
            .gap(ROW_GAP)
            .motion(Spring::NONE)
            .instant_changes()
            .hover_motion_within(Spring::NONE, Spring::NONE)
            .growth(GrowthSpec {
                spring: Spring::NONE,
                ..GrowthSpec::default()
            })
            .virtual_rows(
                program.len(),
                ROW_HEIGHT,
                move |_: &H, i| Cow::Owned(format!("command-{}", keys[i].id())),
                move |s: &H, i| palette_row(s, k, icon_of, panel, rows[i], i),
            )
            .virtual_rows_version(palette.query.text.as_str())
            .virtual_overscan(0.5, 0.25);
        list = list.child(window);
    }
    let list = col()
        .key("command-scroll")
        .w_full()
        .max_h(380.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(12.0)
        .scroll_margin(CLEARANCE_ROWS * (ROW_HEIGHT + ROW_GAP))
        .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
        .child(list);
    let panel = col()
        .key("command-bar")
        .role("dialog")
        .label("Command palette")
        .w(560.0)
        .max_h(440.0)
        .radius(10.0)
        .fill(panel)
        .border(1.0, k.c.border_muted)
        .clip_rounded(10.0)
        .modal(true, |s: &mut H| s.palette_close())
        .child(row().px(6.0).py(6.0).child(field))
        .child(
            el().key("command-rule")
                .h(1.0)
                .w_full()
                .fill(k.c.border_muted),
        )
        .child(list);
    (
        scrim("command-scrim", |s: &mut H| s.palette_close()).fill(k.alpha(k.c.black, 0.28)),
        col()
            .key("command-slot")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .pt(72.0)
            .child(row().w_full().justify_center().child(panel)),
    )
}

/// One command row: its icon, its label and the tray of its chords. Built only for the rows
/// the virtual window mounts; the press handler finds its action by the captured value,
/// never by the row's index, which a re-filter can move.
fn palette_row<A: Action, H: PaletteHost<A> + 'static>(
    s: &H,
    k: &Kit,
    icon_of: fn(A, &Kit) -> &'static Icon,
    panel: Color,
    action: A,
    index: usize,
) -> El {
    let enabled = s.palette_enabled(action);
    let is_selected = index == s.palette().selected;
    let mut line = row()
        .key(format!("command-{}", action.id()))
        .role("option")
        .label(action.label())
        // On an option, checked state reads as selected state: the highlighted row is
        // the selected one, and a command that cannot run reads as disabled.
        .checked(is_selected)
        .disabled(!enabled)
        .w_full()
        .h(ROW_HEIGHT)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(k.radius.sm)
        .child(icon(icon_of(action, k), 14.0).color(if enabled {
            k.c.icon_muted
        } else {
            k.c.icon_faint
        }))
        .child(
            text(action.label())
                .font(k.ty.ui)
                .color(if enabled {
                    k.c.text_base
                } else {
                    k.c.text_faint
                })
                .grow(1.0)
                .truncate(),
        );
    let caps = s.keybinds().keycaps_slice(action);
    if !caps.is_empty() {
        line = line.child(tray(
            k,
            format!("keys-{}", action.id()),
            caps,
            tray_surface(panel, k.c.hover, is_selected),
            KeySize::Small,
        ));
    }
    if is_selected {
        line = line.fill(k.c.hover);
    }
    if enabled {
        line = line
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut H, tx: &mut Tx| {
                s.palette_close();
                s.palette_run(action, tx);
            });
    }
    line
}

fn tray_surface(panel: Color, hover: Color, selected: bool) -> Color {
    if selected {
        panel.mix(hover, hover.a).alpha(panel.a)
    } else {
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selected_tray_surface_is_opaque() {
        let panel = Color::srgb_u8(20, 20, 24);
        let hover = Color::srgba_u8(255, 255, 255, 20);
        let surface = tray_surface(panel, hover, true);
        assert_eq!(surface.a, 1.0);
        let blended = panel.mix(hover, hover.a);
        assert!((surface.r - blended.r).abs() < 1e-6);
        assert!((surface.g - blended.g).abs() < 1e-6);
        assert!((surface.b - blended.b).abs() < 1e-6);
        assert_eq!(tray_surface(panel, hover, false), panel);
    }
}
