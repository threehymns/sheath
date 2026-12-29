//! The `--pick` command line, the decisions it makes about rows and names, the footer's field,
//! and the chrome around them.

use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::{app, fixture};
use rune::Tx;
use std::sync::{Mutex, MutexGuard};

mod answer;
mod cache;
mod cli;
mod confirm;
mod field;
mod footer;
mod portal;
mod shell;
mod state;
mod suggest;
mod support;

/// One process-wide status records the picker's last answer, so tests that read it take this
/// lock from before they land their answer through the assertion. The lock also sets the
/// status to `FAILED`, a value the test's own action must replace, so a `CHOSE` or `CANCELLED`
/// assertion cannot pass on a value another test left behind.
static STATUS_LOCK: Mutex<()> = Mutex::new(());

fn status_lock() -> MutexGuard<'static, ()> {
    let guard = STATUS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    crate::app::pick::fail();
    guard
}

/// The same lock, starting from a recorded cancellation so a test expecting `FAILED` cannot
/// pass on the failure another test left behind.
fn failure_status_lock() -> MutexGuard<'static, ()> {
    let guard = STATUS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&support::request(Mode::Folder, false)));
    app.ask_cancel();
    app.land_pick(&mut Tx::default());
    guard
}
