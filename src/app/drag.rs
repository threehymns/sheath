use super::marquee::Marquee;
use crate::app::{App, FILES};
use crate::places::Section;
use rune::{Drag, Mods, Phase, Tx};
use std::path::PathBuf;

// Points the pointer travels before a press counts as a drag rather than a click.
const DRAG_START: f32 = 3.0;

// Points past a laid-out name that still count as its handle.
const NAME_HANDLE_SLOP: f32 = 6.0;

// Narrowest a name handle gets, in points, so a short name stays grabbable.
const NAME_HANDLE_MIN: f32 = 88.0;

// Points inside the list's top or bottom edge where a drag begins scrolling the rows.
const DRAG_SCROLL_EDGE: f32 = 44.0;

// Fastest drag scroll, in points per second, however far past the edge the pointer goes.
const DRAG_SCROLL_MAX: f32 = 1100.0;

// How far into an area's top or bottom band a pointer has gone: -1 at the top, 1 at the bottom,
// 0 in between.
fn edge_depth(rect: [f32; 4], y: f32) -> f32 {
    let above = (rect[1] + DRAG_SCROLL_EDGE - y) / DRAG_SCROLL_EDGE;
    let below = (y - (rect[1] + rect[3] - DRAG_SCROLL_EDGE)) / DRAG_SCROLL_EDGE;
    let depth = if above > 0.0 {
        -above
    } else if below > 0.0 {
        below
    } else {
        0.0
    };
    depth.clamp(-1.0, 1.0)
}

/// What a drop does with the dragged items: a rename where the volumes allow, a copy where
/// they do not or the user's modifier says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Move,
    Copy,
}

/// The last sidebar-place aim resolved for a drag, keyed on everything that aim read:
/// the place row and the folder it landed in, the name it badge shows at layout, the
/// folder on screen, the live modifiers, and the first selected source (the volume
/// question `resolve_transfer` asks). A pointer wiggle inside the same row's middle
/// replays it on comparisons alone instead of re-asking the disk per move; any key
/// change resolves afresh, live. `active` is false when the place is the folder on
/// screen and no copy key is held, so the row aims at nothing.
#[derive(Clone, PartialEq)]
pub struct PlaceAim {
    pub id: String,
    pub path: PathBuf,
    pub dest_name: Option<String>,
    pub cwd: PathBuf,
    pub mods: Mods,
    pub source: Option<PathBuf>,
    pub active: bool,
    pub op: Transfer,
    // The badge name the miss resolved (from `dest_name`, or from the place a row
    // seeded without one fell back to), replayed with the rest of the aim.
    pub target_name: Option<String>,
}

pub struct FileDrag {
    pub start: (f32, f32),
    pub pointer: (f32, f32),
    press: String,
    pending: Option<String>,
    pending_open: bool,
    pub dragging: bool,
    pub row: Option<usize>,
    // The folder path the row index named when aimed: the drop lands there even if a reload
    // reorders the rows between the last aim and the release.
    pub row_path: Option<PathBuf>,
    // The pointer and list scroll the last aim resolved: while neither changes, a reordered
    // listing must not re-aim the resting pointer at whatever row now sits under it.
    aim_pointer: Option<(f32, f32)>,
    aim_scroll: f32,
    pub place: Option<PathBuf>,
    pub place_id: Option<String>,
    // The last place-row aim this drag resolved, replayed while its key stands.
    pub place_aim: Option<PlaceAim>,
    pub drive: Option<String>,
    // The ancestor folder under the pointer, as a path-bar crumb.
    pub crumb: Option<PathBuf>,
    // The terminal pane is under the pointer: dropping there inserts the paths as shell text
    // instead of moving anything.
    pub terminal: bool,
    pub insert: Option<(Section, usize)>,
    // The modifier keys last heard held, live: pressing one mid-drag turns a move into a copy
    // (or the reverse) without putting the pointer down again.
    pub mods: Mods,
    // What dropping on the target under the pointer would do, resolved from the modifiers,
    // the kind of target and the volumes involved.
    pub op: Transfer,
    // The name of the folder or drive under the pointer, for the badge.
    pub target_name: Option<String>,
}

pub fn list_drag(s: &mut App, drag: &mut Drag, tx: &mut Tx) {
    let at = s.window_point((drag.x, drag.y));
    match drag.phase {
        Phase::Down => {
            let mods = tx.mods();
            s.begin_press(at, mods, tx);
            if drag.clicks >= 2 && !(mods.cmd || mods.ctrl || mods.shift) {
                if let Some(file_drag) = &mut s.file_drag {
                    file_drag.pending_open = true;
                } else {
                    let id = s.index_at_window(at).and_then(|index| s.row_id(index));
                    if let Some(marquee) = &mut s.marquee {
                        marquee.pending_open = id;
                    }
                }
            }
        }
        Phase::Move => s.drag_to(at, tx.mods()),
        // Rune supplies the modifiers held as the button comes up, even when no Move
        // carried a late change: the release is what resolves Copy against Move.
        Phase::Up => s.end_drag(drag.cancelled(), tx.mods()),
    }
}

impl App {
    // Rune reports a pointer in the viewport's own points; the app works in window points.
    pub fn window_point(&self, local: (f32, f32)) -> (f32, f32) {
        (self.rows_view[0] + local.0, self.rows_view[1] + local.1)
    }

    fn on_name_cell(&self, index: usize, at: (f32, f32)) -> bool {
        let Some(entry) = self.listing.row(index) else {
            return false;
        };
        let cell_right = self.rows_view[0] + self.rows_view[2] - self.size_width - self.date_width;
        let widest = (self.rows_view[0] + NAME_HANDLE_MIN).min(cell_right);
        match self.name_at.get(&entry.id) {
            Some(&right) => at.0 <= (right + NAME_HANDLE_SLOP).max(widest).min(cell_right),
            None => at.0 <= cell_right,
        }
    }

    pub fn index_at_window(&self, at: (f32, f32)) -> Option<usize> {
        self.index_at((
            at.0 - self.rows_view[0],
            at.1 - self.rows_view[1] + self.told_offset() - self.overshoot(FILES),
        ))
    }

    pub fn begin_press(&mut self, at: (f32, f32), mods: Mods, tx: &mut Tx) {
        // A fresh press ends any own drag-out whose end never arrived (its row unmounted
        // under it): the stuck flag would otherwise lend other apps' drags own-drag
        // move semantics.
        self.own_drag_out = false;
        self.own_drag_pressed = None;
        self.own_drag_exported = None;
        self.clear_own_drop_left();
        // Alt sweeps a box over a row; a scrolling list has no empty space to start one.
        if mods.alt && self.index_at_window(at).is_some() {
            self.file_drag = None;
            self.marquee = Some(Marquee::begin(
                at,
                self.rows_at(),
                self.selected_ids().into_iter().collect(),
                mods.cmd || mods.ctrl,
                mods.shift,
            ));
            return;
        }
        let Some(index) = self.index_at_window(at) else {
            self.file_drag = None;
            self.marquee = Some(Marquee::begin(
                at,
                self.rows_at(),
                self.selected_ids().into_iter().collect(),
                mods.cmd || mods.ctrl,
                mods.shift,
            ));
            if !mods.shift && !(mods.cmd || mods.ctrl) {
                self.clear_selection();
            }
            return;
        };
        let selected = self
            .row_id(index)
            .is_some_and(|id| self.listing.is_selected(&id));
        if !self.is_grid() && !selected && !self.on_name_cell(index, at) {
            let base = self.selected_ids().into_iter().collect();
            let rows_at = self.rows_at();
            self.file_drag = None;
            self.click_row(index, mods, tx);
            self.marquee = Some(Marquee::begin(
                at,
                rows_at,
                base,
                mods.cmd || mods.ctrl,
                mods.shift,
            ));
            return;
        }
        let plain = !mods.shift && !(mods.cmd || mods.ctrl);
        let inside = self
            .row_id(index)
            .is_some_and(|id| self.listing.selection_len() > 1 && self.listing.is_selected(&id));
        let pending = inside && plain;
        self.marquee = None;
        self.file_drag = self.row_id(index).map(|id| FileDrag {
            start: at,
            pointer: at,
            press: id.clone(),
            pending: pending.then_some(id),
            pending_open: false,
            dragging: false,
            row: None,
            row_path: None,
            aim_pointer: None,
            aim_scroll: 0.0,
            place: None,
            place_id: None,
            place_aim: None,
            drive: None,
            crumb: None,
            terminal: false,
            insert: None,
            mods,
            op: Transfer::Move,
            target_name: None,
        });
        if !pending {
            self.click_row(index, mods, tx);
        }
    }

    pub fn drag_to(&mut self, at: (f32, f32), mods: Mods) {
        if let Some(mut drag) = self.file_drag.take() {
            drag.pointer = at;
            drag.mods = mods;
            let travel = (at.0 - drag.start.0).abs().max((at.1 - drag.start.1).abs());
            if travel < DRAG_START {
                if drag.dragging {
                    drag.dragging = false;
                    drag.row = None;
                    drag.row_path = None;
                    drag.place = None;
                    drag.place_id = None;
                    drag.drive = None;
                    drag.crumb = None;
                    drag.terminal = false;
                    drag.insert = None;
                    drag.target_name = None;
                }
                drag.aim_pointer = Some(drag.pointer);
                drag.aim_scroll = self.list_scroll();
                self.file_drag = Some(drag);
                return;
            }
            drag.dragging = true;
            self.aim_drag(&mut drag);
            drag.aim_pointer = Some(drag.pointer);
            drag.aim_scroll = self.list_scroll();
            self.file_drag = Some(drag);
            return;
        }
        let Some(mut marquee) = self.marquee.take() else {
            return;
        };
        marquee.current = at;
        let travel = (at.0 - marquee.start.0)
            .abs()
            .max((at.1 - marquee.start.1).abs());
        if !marquee.dragging && travel < DRAG_START {
            self.marquee = Some(marquee);
            return;
        }
        marquee.dragging = true;
        self.sweep_box(&marquee);
        self.marquee = Some(marquee);
    }

    pub fn end_drag(&mut self, cancelled: bool, release_mods: Mods) {
        if let Some(mut drag) = self.file_drag.take() {
            if cancelled {
                return;
            }
            if drag.dragging {
                if drag.terminal {
                    self.insert_selection_into_terminal();
                } else if let Some((section, index)) = drag.insert {
                    let ids = self.selected_ids();
                    self.add_places(section, index, &ids);
                } else if let Some(destination) = self.drop_target(&drag) {
                    // The modifiers held at the release resolve the transfer: one pressed
                    // after the last Move (over the target, pointer still) still counts.
                    // A release that carries no modifier key at all — Rune's Up over a
                    // target outside the press element (a path-bar crumb) can arrive
                    // with none even while the copy key is held — falls back to the
                    // modifiers the drag last resolved under, which the poll keeps
                    // live, so a held copy key still copies there.
                    if release_mods.ctrl
                        || release_mods.alt
                        || release_mods.cmd
                        || release_mods.shift
                    {
                        drag.mods = release_mods;
                    }
                    let op = self.resolve_transfer(&drag, &destination, drag.drive.is_some());
                    match op {
                        Transfer::Copy => {
                            self.copy_selection_into(&destination);
                        }
                        Transfer::Move => {
                            self.move_selection_into(&destination);
                        }
                    }
                }
            } else if drag.pending_open {
                self.activate_id(&drag.press);
            } else if let Some(id) = drag.pending {
                self.select_id(&id);
                self.pick_adopt_selection();
            }
            return;
        }
        let Some(marquee) = self.marquee.take() else {
            return;
        };
        if !cancelled {
            if !marquee.dragging
                && let Some(id) = marquee.pending_open
            {
                self.activate_id(&id);
            }
            return;
        }
        self.listing.set_selection(marquee.base);
        self.sync_focus();
    }
    pub(super) fn drag_push(&self, dt: f32) -> Option<(&'static str, f32)> {
        let pointer = match (&self.file_drag, &self.marquee) {
            (Some(drag), _) if drag.dragging => Some(drag.pointer),
            (_, Some(marquee)) if marquee.dragging => Some(marquee.current),
            _ => None,
        };
        let (key, depth) = self.area_push(pointer?)?;
        Some((key, depth * DRAG_SCROLL_MAX * dt))
    }

    // The scroll area a drag pushes: the one under the pointer, smallest first so a panel over
    // the list wins, and how far into its top or bottom band the pointer has gone.
    fn area_push(&self, at: (f32, f32)) -> Option<(&'static str, f32)> {
        let (x, y) = at;
        let mut hit: Option<(&'static str, [f32; 4])> = None;
        for (key, rect) in self.areas.visible_regions() {
            let covers = rect[3] > 0.0
                && x >= rect[0]
                && x <= rect[0] + rect[2]
                && y >= rect[1]
                && y <= rect[1] + rect[3];
            if covers && hit.is_none_or(|(_, best)| rect[2] * rect[3] < best[2] * best[3]) {
                hit = Some((key, rect));
            }
        }
        let (key, rect) = match hit {
            Some(hit) => hit,
            // A pointer just past the list's top or bottom edge still pushes it, as it always
            // has; every other area pushes from inside its own frame only.
            None => {
                let rect = self.rows_view;
                if rect[3] <= 0.0 || x < rect[0] || x > rect[0] + rect[2] {
                    return None;
                }
                (FILES, rect)
            }
        };
        let depth = edge_depth(rect, y);
        (depth != 0.0).then_some((key, depth))
    }

    pub(super) fn follow_drag(&mut self, mods: Mods) {
        if let Some(mut drag) = self.file_drag.take() {
            let scroll = self.list_scroll();
            let moved = drag.aim_pointer != Some(drag.pointer) || drag.aim_scroll != scroll;
            if moved {
                // The pointer travelled or the viewport scrolled: aim afresh at whatever
                // is under the pointer now, with the modifiers held right now.
                drag.mods = mods;
                self.aim_drag(&mut drag);
                drag.aim_pointer = Some(drag.pointer);
                drag.aim_scroll = scroll;
            } else {
                // Neither moved: a listing that landed reordered must not re-aim the
                // resting pointer at a different row. The aimed folder stands (and the
                // badge follows a modifier change), unless that folder is gone. A poll
                // carrying no modifier key at all must not clear a held copy/move key:
                // the poll that runs inside a pointer-up over a target outside the
                // press element (a path-bar crumb) arrives with none even while the
                // key is held, and clearing there would turn the drop into a move. A
                // real pointer move still carries the truthful modifiers via `drag_to`.
                let poll_has_key = mods.ctrl || mods.alt || mods.cmd || mods.shift;
                let held_has_key =
                    drag.mods.ctrl || drag.mods.alt || drag.mods.cmd || drag.mods.shift;
                if drag.mods != mods && (poll_has_key || !held_has_key) {
                    drag.mods = mods;
                    if let Some(destination) = self.drop_target(&drag) {
                        drag.op = self.resolve_transfer(&drag, &destination, drag.drive.is_some());
                    }
                }
                // A terminal target whose pane closed or shell exited under the resting
                // pointer is no longer a target.
                if drag.terminal
                    && !(self.term.accepts_input()
                        && self.terminal_at.is_some_and(|rect| {
                            drag.pointer.0 >= rect[0]
                                && drag.pointer.0 <= rect[0] + rect[2]
                                && drag.pointer.1 >= rect[1]
                                && drag.pointer.1 <= rect[1] + rect[3]
                        }))
                {
                    drag.terminal = false;
                }
                if let Some(path) = &drag.row_path
                    && !(0..self.listing.len()).any(|index| {
                        self.listing
                            .row(index)
                            .is_some_and(|entry| entry.is_dir && &entry.path == path)
                    })
                {
                    drag.row = None;
                    drag.row_path = None;
                    drag.target_name = None;
                }
            }
            self.file_drag = Some(drag);
        } else if let Some(marquee) = self.marquee.take() {
            if marquee.dragging {
                self.sweep_box(&marquee);
            }
            self.marquee = Some(marquee);
        }
    }
}
