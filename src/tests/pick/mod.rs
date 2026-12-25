//! The `--pick` command line, the decisions it makes about rows and names, the footer's field,
//! and the chrome around them.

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
/// lock from before they land their answer through the assertion.
static STATUS_LOCK: Mutex<()> = Mutex::new(());

fn status_lock() -> MutexGuard<'static, ()> {
    STATUS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
