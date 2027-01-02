//! Keeps the desktop icon watcher in step with the setting and turns its changes into a
//! redraw. A window whose setting is off pays nothing here.

use super::ICONS_WAKE;
use crate::app::App;
use rune::Tx;
use std::time::Instant;

impl App {
    pub(super) fn sync_system_icons(&mut self, tx: &mut Tx) -> bool {
        let enabled = self.config.system_icons;
        let mut redraw = self.system_icons.sync(enabled, self.wake.clone());
        let now = Instant::now();
        let poll = self.system_icons.poll(now);
        redraw |= poll.changed;
        match poll.due {
            Some(due) => tx.wake_after_key(ICONS_WAKE, due.saturating_duration_since(now)),
            None => tx.cancel_wake(ICONS_WAKE),
        }
        redraw
    }

    /// The icon generation rows and tiles include, so a reloaded theme rebuilds them.
    pub(crate) fn system_icon_generation(&self) -> u64 {
        self.system_icons.generation()
    }
}

#[cfg(all(
    test,
    not(target_arch = "wasm32"),
    not(target_os = "macos"),
    not(target_os = "windows")
))]
impl App {
    pub(crate) fn set_system_icon_theme(&mut self, dir: std::path::PathBuf) {
        self.system_icons.test_theme(dir);
    }

    pub(crate) fn invalidate_system_icons(&mut self) {
        self.system_icons.invalidate();
    }

    pub(crate) fn prime_system_icons(&mut self, dir: std::path::PathBuf) {
        self.system_icons.sync(true, None);
        self.system_icons.test_theme(dir);
    }
}
