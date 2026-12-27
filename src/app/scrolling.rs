use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{DragAutoScroll, ScrollPos, Tx, WakeKey};
use rune_kit::ToastEvent;

use super::*;

// The file table and the grid share this viewport, and the drag maths works from its offset.
pub const FILES: &str = "files-table";

/// Replaceable wake tokens for the poll's repeating timers. Keyed wakes replace in
/// place, so re-asking every poll keeps one pending entry per source instead of
/// accumulating a duplicate per frame; the source cancels its key when it has
/// nothing due. Ids only need to be unique within this window's runtime.
pub(super) const DRIVES_WAKE: WakeKey = WakeKey::new(1);
pub(super) const WATCH_WAKE: WakeKey = WakeKey::new(2);
pub(super) const TOAST_WAKE: WakeKey = WakeKey::new(3);
pub(super) const DRAG_EDGE_WAKE: WakeKey = WakeKey::new(4);
pub(super) const SETTLE_WAKE: WakeKey = WakeKey::new(6);
pub(super) const SEARCH_WAKE: WakeKey = WakeKey::new(7);

pub fn poll(s: &mut App, t: f64, tx: &mut Tx) -> bool {
    let redraw = s.poll(t, tx);
    // A poll that drew nothing skips the view, so its frame is closed here: left open it would
    // read as a frame that never finished.
    if !redraw {
        s.frame_built();
    }
    redraw
}

/// The nearest folder above `cwd` that still exists, for a folder that has gone: the window
/// opens its parent rather than showing a place that is no longer there.
pub(crate) fn gone_target(cwd: &Path, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    cwd.ancestors()
        .skip(1)
        .find(|ancestor| exists(ancestor))
        .map(Path::to_path_buf)
}

impl App {
    /// The file viewport's offset cell, written by its `on_scroll_offset` observer and read by
    /// hit-testing, drags and the marquee.
    pub fn files_scroll(&self) -> Rc<Cell<ScrollPos>> {
        self.files_scroll_at.clone()
    }

    /// The settings viewport's offset cell, written by its `on_scroll_offset` observer and
    /// read by rule reordering.
    pub(crate) fn settings_scroll(&self) -> Rc<Cell<ScrollPos>> {
        self.settings_scroll_at.clone()
    }

    /// The settings page's scroll offset, which rule reordering adds to the pointer's travel.
    pub(crate) fn settings_scroll_offset(&self) -> f32 {
        self.settings_scroll_at.get().offset[1]
    }

    /// Records the file viewport's rect from its layout and says whether it changed. A new
    /// column count reflows the grid around the focused tile, so reveal it again under the new
    /// columns instead of leaving the old offset pointing at a different row. A width that keeps
    /// the count reflows nothing — the tile's row is unchanged — so no reveal is owed and its
    /// whole-listing scan is skipped.
    pub fn record_view(&mut self, rect: [f32; 4]) -> bool {
        if self.rows_view == rect {
            return false;
        }
        let columns = self.grid_columns();
        let had_width = self.rows_view[2] > 0.0;
        self.rows_view = rect;
        if self.is_grid() && had_width && self.grid_columns() != columns {
            self.reveal_focused();
        }
        true
    }

    /// Whether the toast stack still holds exactly `ids`, in order. A toast replaced by
    /// another keeps the count, so only the identities say the stack changed.
    pub(crate) fn notices_are(&self, ids: &[u64]) -> bool {
        self.notices
            .entries()
            .iter()
            .map(|entry| entry.id)
            .eq(ids.iter().copied())
    }

    /// The list's offset, which the drag, marquee and drop maths work from.
    pub(crate) fn list_scroll(&self) -> f32 {
        self.files_scroll_at.get().offset[1]
    }

    /// Scrolls the list at the edge while a file drag or marquee holds the pointer there.
    /// Rune's pointer-drag mode would also scroll for column and terminal grips dragged over
    /// the list, so the two list gestures use Rune's auto-scroll speed curve directly on the
    /// native viewport's instant scroll request instead.
    fn drag_edge_scroll(&mut self, t: f64, tx: &mut Tx) -> bool {
        let pointer = match (&self.file_drag, &self.marquee) {
            (Some(drag), _) if drag.dragging => Some(drag.pointer),
            (_, Some(marquee)) if marquee.dragging => Some(marquee.current),
            _ => None,
        };
        let Some((x, y)) = pointer else {
            self.drag_scroll_clock = None;
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        };
        let dt = self
            .drag_scroll_clock
            .replace(t)
            .map_or(0.0, |last| (t - last).clamp(0.0, 0.05));
        let rect = self.rows_view;
        let speed = if rect[3] > 0.0 && x >= rect[0] && x <= rect[0] + rect[2] {
            DragAutoScroll::default().speed(y, rect[1], rect[1] + rect[3])
        } else {
            0.0
        };
        if speed == 0.0 {
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        }
        if dt <= 0.0 {
            tx.wake_after_key(DRAG_EDGE_WAKE, std::time::Duration::from_millis(16));
            return false;
        }
        let pos = self.files_scroll_at.get();
        let offset = f64::from(pos.offset[1].max(0.0));
        let max = f64::from(pos.max[1].max(0.0));
        let next = (offset + f64::from(speed) * dt).clamp(0.0, max);
        if (next - offset).abs() <= f64::EPSILON {
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        }
        tx.scroll_to_y_f64(FILES, next);
        tx.wake_after_key(DRAG_EDGE_WAKE, std::time::Duration::from_millis(16));
        true
    }

    /// Asks the next poll to reveal the focused row, through the same `pending_reveal` a
    /// landed rename or creation uses: a layout switch, or a grid reflowed by a new width,
    /// moves the row the focused tile sits in, stranding it off screen at the old offset.
    pub(super) fn reveal_focused(&mut self) {
        if let Some(id) = self.listing.focused() {
            self.pending_reveal = Some(id.to_owned());
        }
    }

    /// The key a pending reveal scrolls to: the entry's listing index through `scroll_key`,
    /// which in the grid is the virtual row holding the tile — the tile's own key sits
    /// inside a row that may not be realized, so scrolling to it reveals nothing — and in
    /// the list is the entry's own id, exactly what the raw id named. An id no longer
    /// shown names nothing either way, and falls back to itself.
    fn reveal_key(&self, id: &str) -> String {
        (0..self.listing.len())
            .find(|&index| self.listing.row_id(index) == Some(id))
            .and_then(|index| self.scroll_key(index))
            .unwrap_or_else(|| id.to_owned())
    }

    /// Answers a `gone` watch poll: the watched folder was removed or moved, or its watcher
    /// ended. A folder still there — a watcher that ended for another reason, or one recreated
    /// at the same path — is watched and read again instead, once, for this one signal: the
    /// poll already stopped the old watcher, so retargeting starts its replacement and a
    /// failure to open that one is reported, not retried here. A folder that is no longer
    /// there opens its nearest surviving ancestor, or home when none survives, exactly as
    /// `leave_drive` sends a window off a drive that has gone.
    fn leave_gone_folder(&mut self) -> bool {
        if crate::vfs::lexists(&self.cwd) {
            let cwd = self.cwd.clone();
            self.watch.retarget(&cwd);
            self.reload();
            return true;
        }
        let target = gone_target(&self.cwd, crate::vfs::is_dir)
            .unwrap_or_else(|| home_dir().unwrap_or_else(root_dir));
        self.navigate(target);
        true
    }

    /// Writes a debounced session value once its changes have settled, and asks to be
    /// woken again when one is still waiting: a held keyboard grip repeats for as long
    /// as it is held, then nothing wakes an idle window, so the settling write is
    /// scheduled here rather than left to the next input. Runs right after
    /// `frame_begins`, which is where `save_settled_panes` records the side panes a
    /// keyboard step just changed, restarting their quiet spell for this same write.
    fn flush_settled_session(&mut self, tx: &mut Tx) {
        if self.pick.is_some() {
            return;
        }
        if self.session.flush_settled() {
            let error = self.session.error().map(str::to_owned);
            self.report_state(crate::session::FILE, error);
        }
        // Keyed, as for the other repeating timers: a poll can run several times while a
        // session change settles, and each re-ask replaces the one pending entry.
        if let Some(wait) = self.session.settle_wait() {
            tx.wake_after_key(SETTLE_WAKE, wait);
        } else {
            tx.cancel_wake(SETTLE_WAKE);
        }
    }

    /// Writes a debounced session value at once, for the window closing: Rune's fast
    /// exit runs no later frame and no destructor, so the settled write a frame would
    /// have made has to happen here. A picker keeps no session state.
    pub(crate) fn flush_session(&mut self) {
        if self.pick.is_some() {
            return;
        }
        if self.session.flush() {
            let error = self.session.error().map(str::to_owned);
            self.report_state(crate::session::FILE, error);
        }
    }

    pub fn poll(&mut self, t: f64, tx: &mut Tx) -> bool {
        let owed_reveal = self.pending_reveal.clone();
        #[cfg(test)]
        self.settle_scan();
        #[cfg(test)]
        self.settle_sort();
        // Everything this frame does on the main thread is timed from here to the view's end.
        self.frame_begins();
        self.flush_settled_session(tx);
        // A toast slides in and out on the kit's transition. A poll's commit is one no input
        // asked for, which Rune lands at once, so ask for the motion when the set changed by
        // the end of the frame, where every path that can raise or retire one has run.
        let notices: Vec<u64> = self
            .notices
            .entries()
            .iter()
            .map(|entry| entry.id)
            .collect();
        let mut redraw = self.land_scan(tx);
        redraw |= self.land_sort();
        redraw |= self.land_pick(tx);
        redraw |= self.sync_pick_name();
        redraw |= self.sync_pick_suggestions();
        redraw |= self.land_find();
        redraw |= self.sync_image_scale();
        redraw |= self.land_preview();
        redraw |= self.land_read();
        redraw |= self.land_thumbs();
        self.request_thumbs();
        redraw |= self.land_folder_size(tx);
        let drive_poll = self.drives.poll();
        redraw |= drive_poll.changed;
        if drive_poll.cleared {
            // A working probe after a failed one takes the notice away; the list itself need not
            // have changed, so the frame still redraws to drop it.
            self.report_drives(None);
            redraw = true;
        }
        if let Some(error) = drive_poll.error {
            self.report_drives(Some(error));
            redraw = true;
        }
        // A probe that found a mounted drive gone or remounted elsewhere moves a window
        // inside it (or leaves it) before any finished command lands: the watcher's `gone`
        // alone misses a drive pulled out from under its mountpoint, whose empty folder
        // husk still looks present on Linux.
        if self.follow_gone_mounts(&drive_poll.gone_mounts) {
            redraw = true;
        }
        for finished in drive_poll.finished {
            self.finish_drive(finished);
            redraw = true;
        }
        redraw |= self.close_stale_drive_menu();
        // A window resting between probes draws nothing, so the next refresh has to be asked
        // for here or a drive plugged in later waits for whatever wakes the window next.
        // Keyed: every poll re-asks with a slightly shorter wait, and the key replaces
        // the one pending entry instead of stacking one per frame.
        if let Some(wait) = self.drives.next_refresh() {
            tx.wake_after_key(DRIVES_WAKE, wait);
        } else {
            tx.cancel_wake(DRIVES_WAKE);
        }
        // Only a reveal owed before this poll began is issued here: it names rows in the tree
        // already on screen, where a landing this poll may have replaced the listing (and
        // with it the grid's row keys) under a reveal raised during the poll itself. That
        // one waits for the next poll, when the tree built from the landed listing is the
        // one on screen and its row keys are the ones `reveal_key` now computes.
        if let Some(id) = &owed_reveal
            && self.pending_reveal.as_deref() == Some(id.as_str())
        {
            self.pending_reveal = None;
            let key = self.reveal_key(id);
            tx.scroll_into_view_in(FILES, key);
        }
        if self.store.poll() {
            self.apply_config();
            redraw = true;
        }
        let watch = self.watch.poll();
        // A folder the platform would not watch is reported once and left unwatched: entering
        // a folder again asks afresh through the same retarget a navigation already makes.
        // A watcher that does open takes the notice away, as a working drive probe does.
        if let Some(error) = watch.error {
            self.report_watch(Some(error));
            redraw = true;
        } else if watch.installed {
            self.report_watch(None);
        }
        if watch.gone {
            // The folder itself went, or its watcher ended: leave it if it is really no
            // longer there, and watch and read it again if it still is. A reload owed by
            // the folder being left must not fire in the one landed on.
            self.watch_reload_due = None;
            self.watch_reload_first = None;
            tx.cancel_wake(WATCH_WAKE);
            redraw |= self.leave_gone_folder();
        } else {
            // A watcher that opens asks for one read: the folder was listed before it existed,
            // so a change in between was never seen. A successful landed scan whose read began
            // at or after the watcher registered already covers that gap, so it asks for none.
            // An archive's listing is re-read on this thread and a search's rows are parked,
            // so an owed request waits for the first frame that is neither rather than
            // being dropped. A change to the folder still refreshes it in both cases.
            if watch.installed {
                let covered = matches!(
                    (watch.opened_at, self.last_scan_began),
                    (Some(opened), Some(began)) if began >= opened
                );
                if !covered {
                    self.reconcile_owed = true;
                }
                // The reconcile read is deferred while a search shows, but the
                // hit rows cached across the opening gap must not be cloned
                // until it lands: drop them so the next find re-stats its hits.
                self.finder.clear_hits();
            }
            let reconcile =
                self.reconcile_owed && !self.in_archive() && !self.listing.is_searching();
            if reconcile {
                self.reconcile_owed = false;
            }
            // A change waits for a quiet spell before it relists the folder: a build or a
            // formatter writes file after file, and relisting (and dropping the search
            // index) per landing is the storm, not the cure. Searching waits longer,
            // because its reload also rebuilds the index and its supplement; either way
            // the wait is capped from the storm's first change, so a folder a build keeps
            // writing still refreshes about once a second. A landed watcher's one
            // reconcile read is not a storm: it reloads at once unless a change is
            // already waiting, whose reload covers it.
            let now = std::time::Instant::now();
            if watch.changed {
                // A watcher change reached the folder holding the archive (or the
                // archive file itself): the next read parses it afresh, as Refresh
                // does. Marked on the change itself, not when the debounced reload
                // fires, so a read landing in the wait cannot answer from the entries
                // the change just made stale.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(archive) = &mut self.archive {
                    archive.mark_stale();
                }
                let quiet = if self.listing.is_searching() {
                    std::time::Duration::from_millis(200)
                } else {
                    std::time::Duration::from_millis(100)
                };
                let first = *self.watch_reload_first.get_or_insert(now);
                let capped = first + std::time::Duration::from_secs(1);
                let due = (now + quiet).min(capped);
                self.watch_reload_due = Some(due);
            }
            let due = self.watch_reload_due.is_some_and(|at| at <= now);
            if due || (reconcile && self.watch_reload_due.is_none()) {
                self.watch_reload_due = None;
                self.watch_reload_first = None;
                self.reload();
                redraw = true;
            }
            // One keyed wake for the pending reload, re-asked each poll with the time
            // left: a storm's changes replace the same entry instead of stacking one
            // per change, and a reload that fired or was dropped leaves none behind.
            match self.watch_reload_due {
                Some(at) => tx.wake_after_key(WATCH_WAKE, at.saturating_duration_since(now)),
                None => tx.cancel_wake(WATCH_WAKE),
            }
        }
        // A folder listing, a file read, or the folder picker finished in the browser.
        if crate::vfs::take_dirty() {
            self.reload();
            redraw = true;
        }
        if let Some(path) = crate::vfs::take_granted() {
            self.accept_granted_folder(path);
            redraw = true;
        }
        if let Some(error) = crate::vfs::take_error() {
            self.error = Some(error);
            redraw = true;
        }
        // The stack retires a toast whose time ran out. A hidden window or a pointer resting on
        // the stack pauses every timer, so a tick then retires nothing.
        let before = self.notices.entries().len();
        let now = self.toast_now();
        self.notices.step(ToastEvent::Tick { now });
        redraw |= self.notices.entries().len() != before;
        // Nothing else may ask for a frame before a toast is due, so the poll that is already
        // running asks for the next one to land on time. Keyed, as for the drives: the
        // due time is the toast clock's, so the wait stays relative, and re-asking
        // each poll replaces the one pending entry.
        if let Some(due) = self.notices.next_due() {
            tx.wake_after_key(
                TOAST_WAKE,
                std::time::Duration::from_secs_f64((due - now).max(0.0)),
            );
        } else {
            tx.cancel_wake(TOAST_WAKE);
        }
        if let Some(edit) = self.rule_edit.as_mut() {
            let dirty = edit.dirty();
            if edit.shown_dirty != dirty {
                edit.shown_dirty = dirty;
                redraw = true;
            }
        }
        if let Some((key, wait)) = self.rule_reveal.clone() {
            if wait == 0 {
                self.rule_reveal = None;
                if self.settings == Some(SettingsTab::Rules) {
                    tx.scroll_key_to(key, 8.0);
                }
            } else {
                self.rule_reveal = Some((key, wait - 1));
                redraw = true;
            }
        }
        redraw |= self.poll_settings_search(t, tx);
        redraw |= self.drag_edge_scroll(t, tx);
        // A file drag or a marquee in flight tracks the rows it sits over, and its badge, its
        // insert line and the box all read the list's position, so a frame that slid the rows
        // must rebuild. Everything else paints the moved viewport itself and skips the view.
        let scroll = self.files_scroll_at.get().offset;
        if scroll != self.files_scroll_seen {
            self.files_scroll_seen = scroll;
            let tracking =
                self.file_drag.is_some() || self.marquee.as_ref().is_some_and(|m| m.dragging);
            redraw |= tracking;
        }
        self.follow_drag(tx.mods());
        redraw |= self.poll_terminal(tx);
        if !self.notices_are(&notices) {
            // A toast replaced by another keeps the count: it still has to draw, and to slide,
            // where a poll's commit is one no input asked for and would otherwise land at once.
            redraw = true;
            tx.animated();
        }
        self.forget_empty_notice_hover();
        redraw
    }
}
