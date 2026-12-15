//! Pending wakes the poll's repeating timers stack up, ignored by default.
//!
//! The drives refresh, the toast expiry, the terminal blink and the session
//! settle re-ask for their next frame on every poll, each time with a slightly
//! shorter wait. Under unkeyed wakes every re-ask is a new pending entry
//! (scheduling dedups only
//! exact-equal deadlines); under keyed wakes it replaces the source's one
//! entry. This drives the real `App::poll` over a fresh `Tx` per poll and
//! applies each transaction to a simulated scheduler with those semantics, so
//! the pending counts and the per-poll cost are the wake bookkeeping's, not a
//! frame's. Report only: no count or timing threshold is asserted, so the same
//! bench runs on the unfixed code to show the growth it removes.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_wake_keys -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::App;
use crate::drives::Drives;
use crate::notice::Notice;
use rune::{KeyedWakeKind, Tx, WakeKey};
use std::collections::HashMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// deadlines the simulated scheduler still holds: unkeyed waits push (an
/// exact-equal deadline dedups, as Rune's scheduler does), keyed waits replace
/// their key's entry, and a cancel removes it.
#[derive(Default)]
struct Pending {
    unkeyed: Vec<f64>,
    keyed: HashMap<WakeKey, f64>,
    unkeyed_requests: usize,
    keyed_requests: usize,
}

impl Pending {
    fn apply(&mut self, tx: &Tx, clock: f64) {
        for wait in tx.requested().wakes() {
            self.unkeyed_requests += 1;
            let deadline = clock + wait.as_secs_f64();
            if !self.unkeyed.contains(&deadline) {
                let at = self.unkeyed.partition_point(|&due| due < deadline);
                self.unkeyed.insert(at, deadline);
            }
        }
        for asked in tx.requested().keyed_wakes() {
            match asked.kind {
                KeyedWakeKind::After(wait) => {
                    self.keyed_requests += 1;
                    self.keyed.insert(asked.key, clock + wait.as_secs_f64());
                }
                KeyedWakeKind::At(due) => {
                    self.keyed_requests += 1;
                    self.keyed.insert(asked.key, due);
                }
                KeyedWakeKind::Cancel => {
                    self.keyed.remove(&asked.key);
                }
                _ => {}
            }
        }
    }

    fn total(&self) -> usize {
        self.unkeyed.len() + self.keyed.len()
    }
}

/// One poll at `clock` against a fresh transaction, applied to the simulated
/// scheduler. Returns how many wakes the poll armed (cancels excluded).
fn drive(app: &mut App, clock: f64, pending: &mut Pending) -> usize {
    let mut tx = Tx::default();
    black_box(crate::app::poll(app, clock, &mut tx));
    let armed = tx.requested().wakes().count()
        + tx.requested()
            .keyed_wakes()
            .filter(|asked| !matches!(asked.kind, KeyedWakeKind::Cancel))
            .count();
    pending.apply(&tx, clock);
    armed
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_wake_keys() {
    let dir = fixture();
    let mut app = app(&dir);
    // The drives source only arms once a probe has landed (checked set, none
    // pending), so land one outright before timing: a working probe and a
    // failing one both set it.
    app.drives = Drives::load();
    let wake: rune::Waker = Arc::new(|| {});
    app.drives.set_waker(wake);
    for _ in 0..2_000 {
        app.drives.poll();
        if app
            .drives
            .next_refresh()
            .is_some_and(|wait| !wait.is_zero())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        matches!(app.drives.next_refresh(), Some(wait) if !wait.is_zero()),
        "the bench needs the drives probe landed before it times their wake"
    );
    app.show_notice(Notice::new(
        "perf-wake",
        "Bench".to_owned(),
        "bench".to_owned(),
        "bench".to_owned(),
    ));
    let mut frame = rune_tty::grid::Frame::default();
    frame.cursor_blink = true;
    app.term.show_for_test(frame);

    let mut pending = Pending::default();
    for i in 0..200 {
        drive(&mut app, i as f64 / 60.0, &mut pending);
    }

    pending = Pending::default();
    let polls = 3_000usize;
    let block = 500usize;
    let mut block_ns = Vec::new();
    let mut last_armed = 0usize;
    for chunk in 0..(polls / block) {
        let at = Instant::now();
        for i in 0..block {
            let clock = (chunk * block + i) as f64 / 60.0;
            last_armed = drive(&mut app, clock, &mut pending);
        }
        block_ns.push(at.elapsed().as_secs_f64() * 1e9 / block as f64);
    }
    assert!(
        pending.unkeyed_requests + pending.keyed_requests > 0 && last_armed > 0,
        "the timed polls must actually arm their timers"
    );
    block_ns.sort_by(f64::total_cmp);
    let median = block_ns[block_ns.len() / 2];
    println!(
        "perf_wake_keys polls={polls} unkeyed_requests={} keyed_requests={} \
         pending_unkeyed={} pending_keyed={} pending_total={} \
         median_ns_per_poll={median:.1}",
        pending.unkeyed_requests,
        pending.keyed_requests,
        pending.unkeyed.len(),
        pending.keyed.len(),
        pending.total(),
    );
}

/// A session value owed over a burst of polls: each poll re-asks for the
/// settling wake a hair sooner than the last. Report only, like
/// `perf_wake_keys` — pre-fix every re-ask is a new unkeyed pending entry,
/// post-fix the one keyed entry is replaced in place.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_wake_keys_session() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut pending = Pending::default();
    let mut session_unkeyed = 0usize;
    let mut columns = [150.0, 92.0, 158.0];
    app.session.remember_columns(columns);
    for i in 0..200 {
        // A settle that lands mid-burst owes a fresh value, so every poll here
        // finds one waiting however the wall clock runs.
        if app.session.settle_wait().is_none_or(|wait| wait.is_zero()) {
            columns[0] += 1.0;
            app.session.remember_columns(columns);
        }
        let mut tx = Tx::default();
        black_box(crate::app::poll(&mut app, i as f64 / 60.0, &mut tx));
        // The settle wait is the poll's only delayed unkeyed ask: the scroll
        // physics' immediate retries are zero waits and stay out of this count.
        session_unkeyed += tx
            .requested()
            .wakes()
            .filter(|wait| !wait.is_zero())
            .count();
        pending.apply(&tx, i as f64 / 60.0);
    }
    assert!(
        session_unkeyed + pending.keyed_requests > 0,
        "the burst must actually ask for its settling wake"
    );
    println!(
        "perf_wake_keys_session polls=200 session_unkeyed_requests={session_unkeyed} \
         unkeyed_requests={} keyed_requests={} pending_unkeyed={} pending_keyed={} \
         pending_total={}",
        pending.unkeyed_requests,
        pending.keyed_requests,
        pending.unkeyed.len(),
        pending.keyed.len(),
        pending.total(),
    );
}
