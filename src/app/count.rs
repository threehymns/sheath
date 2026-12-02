//! A folder's item count, read on a worker.
//!
//! Counting a folder reads it: one `read_dir` walk, which a drive that has gone to sleep or a
//! network share answers in seconds. The frame that selects a row must not wait for that, so the
//! count runs on `Latest` like a folder scan: a newer selection supersedes a queued count, and
//! the frame that lands the answer draws it.

use crate::vfs as fs;
use rune::{Latest, Waker};
use std::path::PathBuf;

/// A finished count, with the row it counted so a stale answer can be dropped.
pub(super) struct Counted {
    pub(super) id: String,
    /// `None` when the folder could not be read, so the pane says there is no preview.
    pub(super) items: Option<usize>,
}

#[derive(Default)]
pub(super) struct Counter {
    jobs: Latest<Counted>,
}

impl Counter {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn request(&mut self, id: &str, path: PathBuf) {
        self.jobs.request(id.to_owned(), move |id| Counted {
            id,
            items: fs::read_dir(&path).ok().map(|read| read.count()),
        });
    }

    pub(super) fn take(&mut self) -> Option<Counted> {
        self.jobs.take()
    }

    pub(super) fn cancel(&mut self) {
        self.jobs.cancel();
    }

    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.jobs.is_pending()
    }
}
