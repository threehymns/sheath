//! Landing a finished transfer on the frame: spending a landed cut, refreshing the
//! folders it changed, and draining accepted work before a close or quit.

use std::path::PathBuf;

use rune::Tx;

use super::super::files;

impl super::super::App {
    /// Lands a finished transfer: spends a landed cut (the system offer rewritten as a
    /// copy only if it is still this cut's offer), then finishes the paste in its origin
    /// folder. A window that moved on keeps the effects and the cut-spending, but takes
    /// neither that folder's selection nor its error banner (the error is deferred under
    /// its origin's key); the folder on screen reloads when it is one the transfer
    /// changed. The next queued transfer starts either way.
    pub(crate) fn land_paste(&mut self, tx: &mut Tx) -> bool {
        let Some(finished) = self.paster.take() else {
            return self.paster.reap_empty();
        };
        let origin_cwd = finished.origin_cwd.clone();
        if let Some(clipboard) = &finished.clipboard
            && clipboard.cut
            && finished.error.is_none()
            && !finished.made.is_empty()
        {
            // A cut is pasted once: the app's own hold of it, when this paste was its,
            // is spent here. The system offer is spent separately, and only if it is
            // still this cut's offer: a Copy the user made while the cut moved wrote
            // both holds since, and rewriting then would replace that newer copy with
            // this cut's moved-away paths, which the next paste prefers. The read
            // answers on a later turn; the rewrite rides it, so no later copy can slip
            // between the check and the write.
            if self
                .clipboard
                .as_ref()
                .is_some_and(|held| held.cut && held.paths == clipboard.paths)
            {
                self.clipboard = None;
            }
            let spent = clipboard.paths.clone();
            tx.read_clipboard_format(
                files::GNOME_COPY_MIME,
                move |_s: &mut super::super::App, data, tx| {
                    if still_ours(data.as_deref(), &spent) {
                        tx.copy_formats(files::clipboard_offer(&spent, false));
                    }
                },
            );
        }
        // The origin view is the folder itself on screen, not an archive opened inside
        // it (whose `cwd` is still that folder): a landing owed by the folder must not
        // install its selection or error over the archive's rows.
        if self.location() == super::super::Location::Folder(origin_cwd.clone()) {
            self.finish_paste(finished.made, finished.error, &origin_cwd);
        } else {
            match &finished.error {
                Some(message) => {
                    self.deferred_errors
                        .insert(origin_cwd.clone(), message.clone());
                }
                None => {
                    self.deferred_errors.remove(&origin_cwd);
                }
            }
            if !self.in_archive() && finished.affected.contains(&self.cwd) {
                self.reload();
            }
        }
        self.paster.start_next();
        true
    }

    /// Runs accepted transfers to their end on this thread, landing each as the poll
    /// would. A close or quit drain calls this before Rune's fast exit ends the process,
    /// so an in-flight copy finishes (or cleans up its own partial destination) instead
    /// of being cut off mid-file; a queued job behind it runs and lands the same way,
    /// never starting past the exit. On the web there is no thread to wait on and no
    /// exit to preempt: transfers there run as page tasks and the page's own close
    /// governs, so there is nothing to drain.
    pub(crate) fn drain_paste(&mut self, tx: &mut Tx) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            while self.paster.active.is_some() || !self.paster.queued.is_empty() {
                if self.land_paste(tx) {
                    continue;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = tx;
    }

    /// Whether a transfer is in flight or queued, for tests that wait it out.
    #[cfg(test)]
    pub(crate) fn is_paste_pending(&self) -> bool {
        self.paster.is_pending()
    }

    #[cfg(test)]
    pub(crate) fn settle_paste(&mut self) {
        let mut tx = Tx::default();
        self.settle_paste_with(&mut tx);
    }

    /// Waits out every queued transfer, landing each with `tx` as the poll would: a landed
    /// cut's offer rewrite goes to the caller's clipboard, not a throwaway's.
    #[cfg(test)]
    pub(crate) fn settle_paste_with(&mut self, tx: &mut Tx) {
        loop {
            if self.paster.worker_running() {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            if self.land_paste(tx) {
                continue;
            }
            break;
        }
        self.settle_scan();
    }
}

/// Whether a system clipboard payload is still the offer of the cut a landing is
/// spending: the GNOME marker still says cut, and the files it names are still that
/// cut's paths. Anything else — a copy made while the cut moved, another app's offer,
/// no offer at all — is someone newer than this landing and must not be rewritten over.
fn still_ours(payload: Option<&[u8]>, spent: &[PathBuf]) -> bool {
    payload.is_some_and(|payload| {
        files::gnome_cut(Some(payload)) == Some(true) && files::gnome_files(payload) == spent
    })
}

#[cfg(test)]
mod tests {
    use super::still_ours;
    use std::path::PathBuf;

    fn payload(marker: &str, paths: &[&str]) -> Vec<u8> {
        let mut out = format!("{marker}\r\n").into_bytes();
        for path in paths {
            out.extend_from_slice(format!("file://{path}\r\n").as_bytes());
        }
        out
    }

    #[test]
    fn only_the_spent_cuts_own_offer_is_still_ours() {
        let spent = [PathBuf::from("/a/report.txt")];
        assert!(still_ours(Some(&payload("cut", &["/a/report.txt"])), &spent));
        assert!(
            !still_ours(Some(&payload("copy", &["/a/report.txt"])), &spent),
            "a copy of the same paths is not the cut's offer"
        );
        assert!(
            !still_ours(Some(&payload("cut", &["/b/other.txt"])), &spent),
            "a newer copy's offer must survive the landing"
        );
        assert!(!still_ours(None, &spent), "no offer, nothing to spend");
    }
}
