use super::super::App;
use super::super::scan::Scan;
use rune::Tx;

impl App {
    pub(crate) fn land_scan(&mut self, tx: &mut Tx) -> bool {
        let Some(scan) = self.scan.take() else {
            return false;
        };
        let landed = self.apply_scan(scan);
        // Say the folder is ready once, at the landing itself: the rows changing on
        // screen is the only sign a screen reader otherwise gets, and the walk lands
        // exactly once because `take` spends the scan. A scan that landed with an
        // error says the error instead of claiming readiness.
        // Only for a folder not just announced: watcher reloads land scans
        // constantly, and repeating the same folder's readiness per landing
        // would talk over every other announcement.
        if landed
            && self.error.is_none()
            && self.announced_folder.as_deref() != Some(self.cwd.as_path())
        {
            self.announced_folder = Some(self.cwd.clone());
            tx.announce(
                format!("Folder contents ready: {}", self.cwd.display()),
                rune::LiveRegion::Polite,
            );
        }
        landed
    }

    /// An index built on the worker has landed: the search runs again over it, so the rows the
    /// keystroke could not answer yet appear.
    pub(crate) fn land_find(&mut self) -> bool {
        if self.finder.land().is_none() {
            return false;
        }
        if self.listing.is_searching() {
            self.apply_filter();
        }
        // A selection owed from a read that landed while the search was still walking (a
        // renamed search hit, say) answers here, where its rows now are — but only while
        // that search is still the one on screen: after it ends, its ids are spent rather
        // than overriding the folder-row selection made in their place.
        if let Some((ids, reveal)) = self.pending_select.take() {
            let ids: Vec<String> = if self.listing.is_searching() {
                ids
            } else {
                ids.into_iter()
                    .filter(|id| !crate::app::entry::is_search_id(id))
                    .collect()
            };
            if !ids.is_empty() {
                self.select_after_read(ids, reveal);
            }
        }
        true
    }

    /// Whether a search is showing and the folder is still being walked for it.
    pub fn is_indexing(&self) -> bool {
        self.listing.is_searching() && self.finder.is_building()
    }

    pub(super) fn apply_scan(&mut self, scan: Scan) -> bool {
        // A read still in flight for the folder around an archive must not land over the
        // archive's own listing, and the other way round.
        if scan.path != self.cwd || scan.archived != self.in_archive() {
            // That scan was for a folder the window has left. An error owed by the folder on
            // screen is not this scan's to apply or discard.
            return false;
        }
        // A search parks the folder's rows while its matches are on screen. A read that lands
        // during one replaces that parked list, so clearing the field shows the folder as it is
        // now rather than as it was when the search began.
        self.listing.adopt(scan.entries);
        self.error = scan.error;
        if self
            .deferred_error
            .as_ref()
            .is_some_and(|(folder, _)| folder == &self.cwd)
            && let Some((_, error)) = self.deferred_error.take()
        {
            self.error = Some(error);
        }
        self.apply_rules();
        if !scan.sorted || scan.sort != self.sort || scan.folders_first != self.config.folders_first
        {
            self.sort_entries();
        }
        self.apply_filter();
        match self.pending_select.take() {
            // While a search is still walking — or the landing listing is still empty
            // (a web folder whose fetch has not landed reads empty first) — a selection
            // owed matches nothing yet: it waits for the real rows instead of being
            // spent on the wrong list (navigation clears it via show()).
            Some((ids, reveal))
                if (self.listing.is_searching() || self.listing.is_empty())
                    && !ids.iter().any(|id| self.listing.find(id).is_some()) =>
            {
                self.pending_select = Some((ids, reveal));
            }
            Some((ids, reveal)) => self.select_after_read(ids, reveal),
            // A refresh answers for the row focused when the new rows land, which a click during
            // the read can have changed. `focus_id` keeps the finished preview on screen while
            // the read for it runs again, so reloading the same row does not flash a placeholder
            // and a row whose contents changed is read again.
            None if scan.keep.is_some() => match self.listing.focused().map(str::to_owned) {
                Some(id) if self.is_visible(&id) => self.focus_id(&id),
                Some(_) => self.clear_selection(),
                None => {}
            },
            None => {}
        }
        true
    }

    fn select_after_read(&mut self, ids: Vec<String>, reveal: bool) {
        self.listing.replace_selection(ids.into_iter().collect());
        let Some(first) = self.listing.focused().map(str::to_owned) else {
            self.clear_selection();
            return;
        };
        self.previewed = None;
        self.sync_focus();
        if reveal {
            self.pending_reveal = Some(first);
        }
    }

    #[cfg(test)]
    pub(crate) fn settle_scan(&mut self) {
        while self.scan.is_pending() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.land_scan(&mut Tx::default());
        // A folder switch also opens its watcher on a worker; the tests that count the handles
        // the app holds wait for that too. `settle` leaves the open for the next poll, which
        // owes the read the same way a frame does.
        self.watch.settle();
    }

    // A search-index walk runs on the pool too, so a test waits for it the same way.
    #[cfg(test)]
    pub(crate) fn settle_find(&mut self) {
        while self.finder.is_building() || self.land_find() {
            while self.finder.is_building() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
}
