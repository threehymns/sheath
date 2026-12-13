use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{ScrollPos, Tx, WakeKey};
use rune_kit::ToastEvent;
use scroll::{Areas, Host, Limits};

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
// 4 is the terminal blink's token (`terminal.rs`): ids are unique per window.
pub(super) const SESSION_WAKE: WakeKey = WakeKey::new(5);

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

impl scroll::Host for App {
    fn areas(&self) -> &Areas {
        &self.areas
    }

    fn areas_mut(&mut self) -> &mut Areas {
        &mut self.areas
    }

    fn scroll_limits(&self, key: &'static str) -> Limits {
        Limits {
            max: self.told(key).get().max[1].max(0.0),
            inertia: self.config.scroll_inertia,
            bounce: self.config.overscroll,
        }
    }

    /// Records a viewport's rect from its layout, and says whether anything the view reads
    /// moved: only the list's own rect sizes the marquee and the grid's columns.
    fn record_area(&mut self, key: &'static str, rect: [f32; 4]) -> bool {
        let sized = key == FILES && self.rows_view != rect;
        if key == FILES {
            // A new column count reflows the grid around the focused tile, so reveal it
            // again under the new columns instead of leaving the old offset pointing at a
            // different row. A width that keeps the count reflows nothing — the tile's row
            // is unchanged — so no reveal is owed and its whole-listing scan is skipped.
            // The count before this rect is the stored `rows_view`'s.
            let columns = self.grid_columns();
            let had_width = self.rows_view[2] > 0.0;
            self.rows_view = rect;
            if self.is_grid() && had_width && self.grid_columns() != columns {
                self.reveal_focused();
            }
        }
        if sized {
            // The new extent changes the thumbnail window (past the first page asked for
            // before any layout sized the viewport), and a layout requests no poll, so
            // ask here or the rows past it wait for the next unrelated wake.
            self.request_thumbs();
        }
        self.areas.set_region(key, rect);
        sized
    }
}

impl App {
    // A view tells every scroll area it builds where it is, so drags know what they are over.
    pub fn begin_view(&self) {
        self.areas.begin_view();
    }

    // The offset cell a viewport writes its position into; the view keeps it across frames.
    pub fn told(&self, key: &'static str) -> Rc<Cell<ScrollPos>> {
        self.areas.offset_cell(key)
    }

    fn told_offset_of(&self, key: &'static str) -> f32 {
        self.told(key).get().offset[1].max(0.0)
    }

    pub(super) fn told_offset(&self) -> f32 {
        self.told_offset_of(FILES)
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

    pub fn overshoot(&self, key: &str) -> f32 {
        self.areas.overshoot(key)
    }

    // The list's offset, which the drag and marquee maths work from.
    pub(super) fn list_scroll(&self) -> f32 {
        self.areas.current(FILES)
    }

    pub(super) fn stop_scrolling(&mut self) {
        self.areas.stop();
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

    pub(super) fn stop_coasting(&mut self) {
        self.areas.stop_coasting();
    }

    pub(super) fn stop_bouncing(&mut self) {
        self.areas.stop_bouncing();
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
            tx.cancel_wake(SESSION_WAKE);
            return;
        }
        if self.session.flush_settled() {
            // The first settled write after startup is the entering folder's owed write
            // landing: it must not dismiss the startup toast that file's problem raised
            // (see `open_in`), only a later write fixing a failure of its own may.
            let held = std::mem::take(&mut self.session_notice_held);
            let error = self.session.error().map(str::to_owned);
            if error.is_some() || !held {
                self.report_state(crate::session::FILE, error);
            }
        }
        // Keyed, as for the drives: every poll re-asks with a slightly shorter
        // wait, and the key replaces the one pending entry instead of stacking
        // one per frame while the value settles.
        if let Some(wait) = self.session.settle_wait() {
            tx.wake_after_key(SESSION_WAKE, wait);
        } else {
            tx.cancel_wake(SESSION_WAKE);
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
        let mut redraw = self.land_scan();
        if redraw {
            // The picker's held drive probe (see `open_in`) starts only once a listing
            // has landed, so it never competed with the scan that gated it.
            self.drives.release_held();
        }
        redraw |= self.land_sort();
        redraw |= self.land_pick(tx);
        redraw |= self.sync_pick_name();
        redraw |= self.sync_pick_suggestions();
        redraw |= self.land_find();
        redraw |= self.land_preview();
        redraw |= self.land_read();
        redraw |= self.land_thumbs();
        // Watch before thumbnails: a landed watcher's reconciliation read must
        // reach the shared pool ahead of the thumbnail flood below, not behind
        // it. Config still polls after this: its navigations supersede a scan
        // submitted here (latest-wins; stale paths never land).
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
        // Drives ahead of the watcher's `gone` fallback: a probe that found this folder's
        // drive remounted elsewhere moves the window mount-relative, suffix kept, only
        // while `cwd` still names the old mount — the fallback below would replace it
        // with the nearest surviving ancestor first and lose the suffix (or miss the
        // mount entirely). The rest of the drive poll lands below, after thumbnails.
        let drive_poll = self.drives.poll();
        let drive_followed = self.follow_gone_mounts(&drive_poll.gone_mounts);
        if drive_followed {
            redraw = true;
        }
        if watch.gone && !drive_followed {
            // The folder itself went, or its watcher ended: leave it if it is really no
            // longer there, and watch and read it again if it still is. A reload owed by
            // the folder being left must not fire in the one landed on.
            self.watch_reload_due = None;
            self.watch_reload_first = None;
            tx.cancel_wake(WATCH_WAKE);
            redraw |= self.leave_gone_folder();
        } else if !watch.gone {
            // A watcher that opens asks for one read: the folder was listed before it existed,
            // so a change in between was never seen. An archive's listing is re-read on this
            // thread and a search's rows are parked, so the request waits for the first frame
            // that is neither rather than being dropped. A change to the folder still
            // refreshes it in both cases.
            if watch.installed {
                self.reconcile_owed = true;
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
        } else {
            // Gone, but the drive follow above already navigated away from the folder it
            // named: that watch result is discarded, and the navigation cleared the
            // reload dues owed there.
            tx.cancel_wake(WATCH_WAKE);
        }
        self.request_thumbs();
        redraw |= self.land_folder_size();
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
        for finished in drive_poll.finished {
            self.finish_drive(finished);
            redraw = true;
        }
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
        let config_poll = self.store.poll();
        if config_poll.changed {
            self.apply_config();
            redraw = true;
        } else if config_poll.warned {
            // A watcher warning with no document change: redraw so it shows, without
            // reloading documents that did not change.
            redraw = true;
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
        // A file drag or a marquee in flight tracks the rows it sits over, and its badge, its
        // insert line and the box all read the list's position, so a frame that slid the rows
        // must rebuild. Everything else paints the moved viewport itself and skips the view.
        let tracking =
            self.file_drag.is_some() || self.marquee.as_ref().is_some_and(|m| m.dragging);
        self.areas.known_into(&mut self.known_areas);
        for &key in &self.known_areas {
            let dt = self.areas.begin_frame(key, t);
            let limits = self.scroll_limits(key);
            // A drag pushes the area under the pointer; the other areas stand still.
            let push = self
                .drag_push(dt)
                .filter(|(target, _)| *target == key)
                .map_or(0.0, |(_, points)| points);
            let out = self.areas.step_key(key, limits, push, tx);
            redraw |= out.redraw || (tracking && out.moved);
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
