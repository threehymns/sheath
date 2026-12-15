use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use rune::{Live, ScrollPos, Tx, WheelEvent};

use crate::scroll::{Limits, Scroll, Step};

/// Every scroll area's physics, the offset each viewport last reported, and where it was drawn.
/// A view registers the areas it builds, so one that is not on screen costs nothing.
#[derive(Default)]
pub struct Areas {
    states: BTreeMap<&'static str, Scroll>,
    told: RefCell<BTreeMap<&'static str, Rc<Cell<ScrollPos>>>>,
    overs: RefCell<BTreeMap<&'static str, Live<[f32; 2]>>>,
    regions: RefCell<BTreeMap<&'static str, [f32; 4]>>,
    shown: RefCell<BTreeSet<&'static str>>,
}

/// What one area's frame did. `redraw`: the view must rebuild for a reason other than the
/// overshoot, which paints through its live cell. `moved`: the viewport's offset changed, for
/// the host to weigh against state the view reads at its position (a drag or a marquee).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub redraw: bool,
    pub moved: bool,
}

impl Areas {
    fn told(&self, key: &'static str) -> Rc<Cell<ScrollPos>> {
        if let Some(cell) = self.told.borrow().get(key) {
            return cell.clone();
        }
        let cell = Rc::new(Cell::new(ScrollPos::default()));
        self.told.borrow_mut().insert(key, cell.clone());
        cell
    }

    /// The offset cell a viewport writes its position into; the view keeps it across frames.
    pub fn offset_cell(&self, key: &'static str) -> Rc<Cell<ScrollPos>> {
        self.told(key)
    }

    /// The live overshoot cell a view binds its content to, so a pull past an end and the
    /// spring back paint shifted without rebuilding the view. Seeded from the area's current
    /// overshoot, so a first build mid-pull starts where the rows already are.
    pub fn overshoot_cell(&self, key: &'static str) -> Live<[f32; 2]> {
        if let Some(cell) = self.overs.borrow().get(key) {
            return cell.clone();
        }
        let cell = Live::new([0.0, self.overshoot(key)]);
        self.overs.borrow_mut().insert(key, cell.clone());
        cell
    }

    /// Publishes the area's overshoot to its live cell. Every mutation of the physics ends
    /// here, so the cell always reads what [`Scroll::overshoot`] holds.
    fn sync_overshoot(&self, key: &'static str) {
        let cell = self.overshoot_cell(key);
        cell.set([0.0, self.overshoot(key)]);
    }

    fn state(&mut self, key: &'static str) -> &mut Scroll {
        self.states.entry(key).or_default()
    }

    pub fn known(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        self.known_into(&mut out);
        out
    }

    /// The known keys in `out`, cleared first: a poll that walks them every frame reuses its
    /// own buffer instead of allocating a fresh vector per frame.
    pub fn known_into(&self, out: &mut Vec<&'static str>) {
        out.clear();
        out.extend(self.told.borrow().keys().copied());
    }

    // The areas this build drew, so a panel that closed stops pushing at once.
    pub fn begin_view(&self) {
        self.shown.borrow_mut().clear();
    }

    pub fn mark_shown(&self, key: &'static str) {
        self.shown.borrow_mut().insert(key);
    }

    pub fn set_region(&mut self, key: &'static str, rect: [f32; 4]) {
        self.regions.borrow_mut().insert(key, rect);
    }

    pub fn visible_regions(&self) -> Vec<(&'static str, [f32; 4])> {
        let shown = self.shown.borrow();
        let regions = self.regions.borrow();
        shown
            .iter()
            .filter_map(|key| regions.get(key).map(|rect| (*key, *rect)))
            .collect()
    }

    pub fn current(&self, key: &str) -> f32 {
        self.states.get(key).map_or(0.0, Scroll::current)
    }

    pub fn overshoot(&self, key: &str) -> f32 {
        self.states.get(key).map_or(0.0, Scroll::overshoot)
    }

    pub fn each(&mut self, f: impl Fn(&mut Scroll)) {
        let keys: Vec<&'static str> = self.states.keys().copied().collect();
        for state in self.states.values_mut() {
            f(state);
        }
        for key in keys {
            self.sync_overshoot(key);
        }
    }

    pub fn wheel(&mut self, key: &'static str, wheel: &WheelEvent, limits: Limits) -> Option<Step> {
        let step = self.state(key).wheel(wheel, limits);
        self.sync_overshoot(key);
        step
    }

    pub fn nudge(&mut self, key: &'static str, points: f32, max: f32) -> Step {
        let step = self.state(key).nudge(points, max);
        self.sync_overshoot(key);
        step
    }

    /// Starts one area's frame from the offset the viewport reported, and returns the elapsed
    /// time the drag maths needs.
    pub fn begin_frame(&mut self, key: &'static str, t: f64) -> f32 {
        let told = self.told(key).get().offset[1].max(0.0);
        let state = self.state(key);
        state.observe(told);
        state.frame(t)
    }

    /// The drag push and the physics for this frame, applied by the crate. The overshoot the
    /// frame springs publishes to the area's live cell, so [`Progress::redraw`] (kept for a
    /// step that changes what the view paints) is the only part that rebuilds the view; the
    /// rest paints itself shifted.
    pub fn step_key(
        &mut self,
        key: &'static str,
        limits: Limits,
        push: f32,
        tx: &mut Tx,
    ) -> Progress {
        let state = self.state(key);
        let nudged = state.nudge(push, limits.max);
        let stepped = state.step(limits);
        let progress = Progress {
            redraw: nudged.redraw || stepped.redraw,
            moved: nudged.scroll_to.is_some() || stepped.scroll_to.is_some(),
        };
        self.sync_overshoot(key);
        crate::area::apply(key, nudged, tx);
        crate::area::apply(key, stepped, tx);
        progress
    }

    pub fn stop(&mut self) {
        self.each(Scroll::stop);
    }

    pub fn stop_coasting(&mut self) {
        self.each(Scroll::stop_coast);
    }

    pub fn stop_bouncing(&mut self) {
        self.each(Scroll::stop_bounce);
    }
}
