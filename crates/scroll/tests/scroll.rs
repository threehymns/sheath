use rune::{GesturePhase, ScrollSource, WheelEvent};

use scroll::{Areas, Limits, Scroll, Step};

/// The viewport as the tests drive it: it applies what a step asks for and reports where it
/// landed.
struct Viewport {
    at: f32,
    max: f32,
}

impl Viewport {
    fn new(max: f32) -> Viewport {
        Viewport { at: 0.0, max }
    }

    fn apply(&mut self, step: &Step) {
        if let Some(at) = step.scroll_to {
            self.at = at.clamp(0.0, self.max);
        }
    }
}

fn frame(v: &mut Viewport, s: &mut Scroll, l: Limits, t: f64) -> Step {
    s.observe(v.at);
    s.frame(t);
    let step = s.step(l);
    v.apply(&step);
    step
}

fn limits(max: f32) -> Limits {
    Limits {
        max,
        inertia: true,
        bounce: true,
    }
}

fn wheel(s: &mut Scroll, v: &mut Viewport, l: Limits, dy: f32) {
    let event = WheelEvent::new(0.0, dy)
        .precise(true)
        .phase(GesturePhase::Moved);
    if let Some(step) = s.wheel(&event, l) {
        v.apply(&step);
    }
}

fn gesture(s: &mut Scroll, v: &mut Viewport, l: Limits, dy: f32, phase: GesturePhase) {
    let event = WheelEvent::new(0.0, dy).precise(true).phase(phase);
    if let Some(step) = s.wheel(&event, l) {
        v.apply(&step);
    }
}

fn tick(t: &mut f64) -> f64 {
    *t += 1.0 / 60.0;
    *t
}

fn coast_after(deltas: &[f32]) -> f32 {
    let l = limits(20_000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for (i, &dy) in deltas.iter().enumerate() {
        let phase = if i == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, dy, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    let lifted = v.at;
    for _ in 0..120 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    v.at - lifted
}

fn coast_after_moved(deltas: &[f32]) -> f32 {
    let l = limits(20_000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for &dy in deltas {
        wheel(&mut s, &mut v, l, dy);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let lifted = v.at;
    for _ in 0..120 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    v.at - lifted
}

#[test]
fn a_trackpad_without_phases_that_slows_before_lifting_almost_stops() {
    let flicked = coast_after_moved(&[-30.0; 4]);
    let stopped = coast_after_moved(&[-30.0, -30.0, -10.0, -4.0, -1.0]);
    assert!(flicked > 100.0, "a flick carries {flicked} points");
    assert!(
        stopped < 1.0,
        "a release on a stop carries almost nothing: {flicked} -> {stopped}"
    );
}

#[test]
fn a_gesture_that_slows_before_lifting_almost_stops() {
    let flicked = coast_after(&[-30.0, -30.0, -30.0, -30.0]);
    let stopped = coast_after(&[-30.0, -30.0, -10.0, -4.0, -1.0]);
    assert!(flicked > 100.0, "a flick carries {flicked} points");
    assert!(
        stopped < 1.0,
        "a release on a stop carries almost nothing: {flicked} -> {stopped}"
    );
}

#[test]
fn a_sustained_fast_flick_gets_an_extra_push() {
    let steady = coast_after_moved(&[-60.0; 5]);
    let slowed = coast_after_moved(&[-60.0, -60.0, -60.0, -20.0, -20.0]);
    assert!(
        steady > slowed * 2.0,
        "a flick that stays fast carries further: steady {steady}, slowed {slowed}"
    );
}

#[test]
fn one_slow_frame_does_not_kill_a_fast_flick() {
    let steady = coast_after_moved(&[-60.0; 5]);
    let blipped = coast_after_moved(&[-60.0, -60.0, -60.0, -10.0, -60.0]);
    assert!(
        blipped > steady * 0.9,
        "a single slow frame leaves the flick intact: steady {steady}, blipped {blipped}"
    );
}

#[test]
fn a_hard_flick_carries_a_lot_further() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for _ in 0..4 {
        wheel(&mut s, &mut v, l, -30.0);
    }
    frame(&mut v, &mut s, l, tick(&mut t));
    let lifted = v.at;
    for _ in 0..240 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let coasted = v.at - lifted;
    assert!(
        coasted > 1200.0,
        "a hard flick carries {coasted} points, not a screenful"
    );
}

#[test]
fn fingers_on_the_trackpad_stop_the_coast_where_it_is() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for _ in 0..4 {
        wheel(&mut s, &mut v, l, -20.0);
    }
    frame(&mut v, &mut s, l, tick(&mut t));
    for _ in 0..3 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let before = v.at;
    let began = WheelEvent::new(0.0, 0.0)
        .precise(true)
        .phase(GesturePhase::Began);
    let step = s
        .wheel(&began, l)
        .expect("fingers landing belong to the scroll");
    let back = step.scroll_to.expect("the coast's last step is taken back");
    assert!(back < before, "the rows go back to where they were drawn");
    v.apply(&step);
    let stopped = v.at;
    for _ in 0..10 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        (v.at - stopped).abs() < 0.01,
        "the rows stopped under the fingers: {stopped} -> {}",
        v.at
    );
}

#[test]
fn fingers_that_never_lift_never_coast() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for frame_index in 0..4 {
        let phase = if frame_index == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, -20.0, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let held = v.at;
    for _ in 0..3 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        (v.at - held).abs() < 0.01,
        "a held gesture doesn't coast: {held} -> {}",
        v.at
    );
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    for _ in 0..5 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        v.at > held + 10.0,
        "lifting the fingers starts the coast: {held} -> {}",
        v.at
    );
}

#[test]
fn resting_the_fingers_clears_the_inertia() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for frame_index in 0..4 {
        let phase = if frame_index == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, -20.0, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let held = v.at;
    for _ in 0..60 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    for _ in 0..10 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        (v.at - held).abs() < 0.01,
        "resting the fingers clears the inertia: {held} -> {}",
        v.at
    );
}

fn glide_after_hold(hold: usize) -> f32 {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for frame_index in 0..4 {
        let phase = if frame_index == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, -20.0, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    for _ in 0..hold {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    let lifted = v.at;
    for _ in 0..120 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    v.at - lifted
}

#[test]
fn resting_before_lifting_takes_the_speed_away_fast() {
    let quick = glide_after_hold(0);
    let resting = glide_after_hold(5);
    assert!(quick > 100.0, "lifting at once carries {quick} points");
    assert!(
        resting < quick * 0.6,
        "resting takes the speed away: {quick} -> {resting}"
    );
}

#[test]
fn a_pause_with_no_frames_still_clears_the_inertia() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for frame_index in 0..4 {
        let phase = if frame_index == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, -20.0, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    let held = v.at;
    t += 2.0;
    frame(&mut v, &mut s, l, t);
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    for _ in 0..10 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        (v.at - held).abs() < 0.01,
        "a long rest clears the inertia: {held} -> {}",
        v.at
    );
}

#[test]
fn a_gesture_that_never_reports_its_end_still_lets_inertia_run() {
    let l = limits(6000.0);
    let mut v = Viewport::new(l.max);
    let mut s = Scroll::default();
    let mut t = 0.0;
    frame(&mut v, &mut s, l, t);
    for frame_index in 0..4 {
        let phase = if frame_index == 0 {
            GesturePhase::Began
        } else {
            GesturePhase::Moved
        };
        gesture(&mut s, &mut v, l, -20.0, phase);
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    for _ in 0..90 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    wheel(&mut s, &mut v, l, -20.0);
    frame(&mut v, &mut s, l, tick(&mut t));
    gesture(&mut s, &mut v, l, 0.0, GesturePhase::Ended);
    frame(&mut v, &mut s, l, tick(&mut t));
    let lifted = v.at;
    for _ in 0..10 {
        frame(&mut v, &mut s, l, tick(&mut t));
    }
    assert!(
        v.at > lifted + 5.0,
        "inertia still runs after a lost gesture end: {lifted} -> {}",
        v.at
    );
}

const AREA: &str = "files-table";

fn report(areas: &Areas, at: f32, source: ScrollSource) {
    let cell = areas.offset_cell(AREA);
    let mut pos = cell.get();
    pos.offset = [0.0, at];
    pos.source = source;
    cell.set(pos);
}

/// One frame the way the poll runs it: the viewport's report is observed, then the physics
/// steps and the viewport applies what the step asks for.
fn areas_frame(
    areas: &mut Areas,
    v: &mut Viewport,
    l: Limits,
    t: f64,
    source: ScrollSource,
) -> Step {
    report(areas, v.at, source);
    areas.begin_frame(AREA, t);
    let stepped = std::cell::Cell::new(Step::NONE);
    areas.each(|s| stepped.set(s.step(l)));
    v.apply(&stepped.get());
    stepped.get()
}

/// A frame with no new report: the told cell still holds its last one.
fn raw_frame(areas: &mut Areas, v: &mut Viewport, l: Limits, t: f64) {
    areas.begin_frame(AREA, t);
    let stepped = std::cell::Cell::new(Step::NONE);
    areas.each(|s| stepped.set(s.step(l)));
    v.apply(&stepped.get());
}

/// An area a flick has set coasting: the next frames move the viewport on their own.
fn coasting() -> (Areas, Viewport, f64) {
    let l = limits(6000.0);
    let mut areas = Areas::default();
    let mut v = Viewport::new(l.max);
    let mut t = 0.0;
    areas_frame(&mut areas, &mut v, l, t, ScrollSource::Programmatic);
    for _ in 0..4 {
        let event = WheelEvent::new(0.0, -30.0)
            .precise(true)
            .phase(GesturePhase::Moved);
        if let Some(step) = areas.wheel(AREA, &event, l) {
            v.apply(&step);
        }
        t = tick(&mut t);
        areas_frame(&mut areas, &mut v, l, t, ScrollSource::Programmatic);
    }
    for _ in 0..3 {
        t = tick(&mut t);
        areas_frame(&mut areas, &mut v, l, t, ScrollSource::Programmatic);
    }
    (areas, v, t)
}

#[test]
fn a_scroll_bar_drag_stops_the_coast() {
    let l = limits(6000.0);
    let (mut areas, mut v, mut t) = coasting();
    assert!(v.at > 100.0, "the flick is coasting: {}", v.at);
    // The bar drives the viewport itself, landing further on with no step of ours.
    v.at += 300.0;
    t = tick(&mut t);
    areas_frame(&mut areas, &mut v, l, t, ScrollSource::Direct);
    let landed = v.at;
    for _ in 0..10 {
        t = tick(&mut t);
        areas_frame(&mut areas, &mut v, l, t, ScrollSource::Direct);
    }
    assert!(
        (v.at - landed).abs() < 0.01,
        "the bar's landing stops the coast: {landed} -> {}",
        v.at
    );
}

#[test]
fn a_programmatic_jump_keeps_the_coast() {
    let l = limits(6000.0);
    let (mut areas, mut v, mut t) = coasting();
    // A reveal lands the viewport where the app wants it; the steps carrying the coast
    // are the app's own, so it runs on from the new place.
    v.at += 300.0;
    t = tick(&mut t);
    areas_frame(&mut areas, &mut v, l, t, ScrollSource::Programmatic);
    let landed = v.at;
    for _ in 0..10 {
        t = tick(&mut t);
        areas_frame(&mut areas, &mut v, l, t, ScrollSource::Programmatic);
    }
    assert!(
        v.at > landed + 10.0,
        "the coast runs on from the jump: {landed} -> {}",
        v.at
    );
}

#[test]
fn a_direct_report_that_did_not_move_keeps_a_new_coast() {
    let l = limits(6000.0);
    let (mut areas, mut v, mut t) = coasting();
    // Land the bar and let that report be observed, stopping the first coast.
    v.at += 300.0;
    t = tick(&mut t);
    areas_frame(&mut areas, &mut v, l, t, ScrollSource::Direct);
    // A new flick's deltas arrive while the told cell still holds the bar's last Direct
    // report at the offset just observed. Re-reading it must not stop the new coast:
    // nothing in it moved.
    let event = WheelEvent::new(0.0, -30.0)
        .precise(true)
        .phase(GesturePhase::Moved);
    let _ = areas.wheel(AREA, &event, l);
    let held = v.at;
    for _ in 0..10 {
        t = tick(&mut t);
        raw_frame(&mut areas, &mut v, l, t);
    }
    assert!(
        v.at > held + 10.0,
        "the sticky Direct report stops nothing: {held} -> {}",
        v.at
    );
}
