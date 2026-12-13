//! How a picker request waits for its window to close: on the child's pidfd where one could
//! be had, by polling where it could not. Either way the slot lock is held only to reap —
//! never across a sleep — so `Close` can still get in and kill the child while the wait
//! sleeps, and a pidfd is only ever a hint to go and reap: the status always comes from
//! `try_wait` under the lock.

use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The child's pidfd, wrapped for async reading: it becomes readable as the child exits, so
/// the reply can follow the exit at once instead of the next poll. `None` where no pidfd
/// could be had (a kernel without `pidfd_open`, say, or one that could not be registered
/// with the reactor); the caller then keeps polling as it always has.
#[cfg(target_os = "linux")]
pub(super) fn pidfd_exit(child: &Child) -> Option<async_io::Async<std::os::fd::OwnedFd>> {
    let fd = rustix::process::pidfd_open(
        rustix::process::Pid::from_child(child),
        rustix::process::PidfdFlags::empty(),
    )
    .ok()?;
    async_io::Async::new(fd).ok()
}

/// Waits for the child in `slot` to exit and answers with its exit code. On Linux with a
/// pidfd at hand, sleeps on the pidfd becoming readable and then reaps; if that wait fails
/// or the child is somehow not yet reapable, polling takes over rather than sleeping on a
/// pidfd that stays readable.
#[cfg(target_os = "linux")]
pub(super) async fn wait_for_exit(
    slot: &Arc<Mutex<Option<Child>>>,
    exit_wait: Option<&async_io::Async<std::os::fd::OwnedFd>>,
) -> Option<i32> {
    if let Some(exit_wait) = exit_wait {
        if exit_wait.readable().await.is_ok() {
            if let Some(code) = reap(slot) {
                return code;
            }
        }
    }
    wait_poll(slot).await
}

/// Waits for the child in `slot` to exit and answers with its exit code, by polling: no
/// pidfd exists on this OS to sleep on.
#[cfg(not(target_os = "linux"))]
pub(super) async fn wait_for_exit(slot: &Arc<Mutex<Option<Child>>>) -> Option<i32> {
    wait_poll(slot).await
}

/// Takes the child's exit code if it has exited, holding the slot's lock only for the
/// check. The outer `Some` means the wait is over — a poisoned lock or a missing child
/// answer with no code rather than waiting on a child that can no longer be reaped.
fn reap(slot: &Arc<Mutex<Option<Child>>>) -> Option<Option<i32>> {
    let mut guard = match slot.lock() {
        Ok(guard) => guard,
        Err(_) => return Some(None),
    };
    match guard.as_mut() {
        None => Some(None),
        Some(child) => match child.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            Err(_) => Some(None),
        },
    }
}

/// The wait by short yields: the pause grows to a 10ms ceiling, so an idle dialog checks
/// its window a hundred times a second at most — negligible for a single dialog — and the
/// exit is seen at the next poll within 10ms.
async fn wait_poll(slot: &Arc<Mutex<Option<Child>>>) -> Option<i32> {
    let mut pause = Duration::from_millis(2);
    loop {
        if let Some(code) = reap(slot) {
            return code;
        }
        async_io::Timer::after(pause).await;
        pause = (pause * 2).min(Duration::from_millis(10));
    }
}
