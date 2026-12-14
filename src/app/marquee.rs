use super::{App, FILES};
use std::collections::BTreeSet;

pub struct Marquee {
    pub start: (f32, f32),
    pub current: (f32, f32),
    // Rows' distance from the viewport top at the press, so the corner moves with them.
    rows_at: f32,
    pub(super) base: BTreeSet<String>,
    // The swept indices the applied selection was derived from, under the listing
    // version that resolved them to rows and the selection version that application
    // produced: the same triple re-derives the same selection, and any selection
    // change made outside the sweep bumps the selection version past it.
    last_swept: Option<(u64, u64, Vec<usize>)>,
    toggle: bool,
    extend: bool,
    pub dragging: bool,
    pub(super) pending_open: Option<String>,
}

impl Marquee {
    pub(super) fn begin(
        start: (f32, f32),
        rows_at: f32,
        base: BTreeSet<String>,
        toggle: bool,
        extend: bool,
    ) -> Marquee {
        Marquee {
            start,
            current: start,
            rows_at,
            base,
            last_swept: None,
            toggle,
            extend,
            dragging: false,
            pending_open: None,
        }
    }
}

impl App {
    pub(super) fn sweep_box(&mut self, marquee: &mut Marquee) {
        let indices = self.indices_in_box(self.marquee_start(marquee), marquee.current);
        let version = self.listing.version();
        let selection_version = self.listing.selection_version();
        // The base is the press-time snapshot and the version pins index to row, so an
        // unchanged triple is the selection already applied. Skipping it keeps a pointer
        // creeping inside one cell -- or a poll resting mid-drag -- from rebuilding the
        // whole selection, every base id cloned, per event. A listing change bumps the
        // version, leaving the swept rows changes the indices, a selection change made
        // outside the sweep (select-all behind the held pointer) bumps the selection
        // version, and text typed in the picker field behind the held pointer leaves the
        // field naming a typed path instead of the swept rows: each re-derives, and the
        // re-derivation adopts the swept rows into the field again. An untouched field
        // fails none of these, so the fast path -- and its skipped rebuild -- stands.
        if !self.pick_field_is_typed()
            && marquee
                .last_swept
                .as_ref()
                .is_some_and(|(seen_version, seen_selection, swept)| {
                    *seen_version == version
                        && *seen_selection == selection_version
                        && *swept == indices
                })
        {
            return;
        }
        let swept: BTreeSet<String> = indices
            .iter()
            .filter_map(|&i| self.listing.row_id(i).map(str::to_owned))
            .collect();
        let selection = if marquee.extend {
            marquee.base.union(&swept).cloned().collect()
        } else if marquee.toggle {
            marquee.base.symmetric_difference(&swept).cloned().collect()
        } else {
            swept
        };
        self.listing.set_selection(selection);
        marquee.last_swept = Some((version, self.listing.selection_version(), indices));
        self.sync_focus();
        // A sweep chooses the rows it covers, as a click does: the field goes back to naming
        // them, so a path typed before -- or, behind the held pointer, after -- the sweep is
        // not what Accept answers with.
        self.pick_adopt_swept_selection();
    }

    fn indices_in_box(&self, a: (f32, f32), b: (f32, f32)) -> Vec<usize> {
        if self.listing.is_empty() {
            return Vec::new();
        }
        let view = self.rows_view;
        let offset = self.list_scroll() - self.overshoot(FILES);
        let height = self.content_height();
        let top = (a.1.min(b.1) - view[1] + offset).clamp(0.0, height);
        let bottom = (a.1.max(b.1) - view[1] + offset).clamp(0.0, height);
        if top >= height {
            return Vec::new();
        }
        if self.is_grid() {
            let (left, right) = (
                a.0.min(b.0).max(view[0]) - view[0],
                a.0.max(b.0).min(view[0] + view[2]) - view[0],
            );
            self.grid_indices_in_rect(left, top, right, bottom)
        } else {
            let first = self.index_at((0.0, top)).unwrap_or(0);
            let last = self
                .index_at((0.0, bottom))
                .unwrap_or(self.listing.len().saturating_sub(1));
            (first..=last.min(self.listing.len() - 1)).collect()
        }
    }

    fn marquee_start(&self, marquee: &Marquee) -> (f32, f32) {
        let moved = self.rows_at() - marquee.rows_at;
        (marquee.start.0, marquee.start.1 - moved)
    }

    pub(super) fn rows_at(&self) -> f32 {
        self.list_scroll() - self.overshoot(FILES)
    }

    pub fn marquee_rect(&self) -> Option<[f32; 4]> {
        let marquee = self.marquee.as_ref().filter(|m| m.dragging)?;
        let start = self.marquee_start(marquee);
        let (left, right) = (
            start.0.min(marquee.current.0),
            start.0.max(marquee.current.0),
        );
        let (top, bottom) = (
            start.1.min(marquee.current.1),
            start.1.max(marquee.current.1),
        );
        let (width, height) = (right - left, bottom - top);
        if height <= 0.0 {
            return None;
        }
        Some([left, top, width.max(1.0), height])
    }
}
