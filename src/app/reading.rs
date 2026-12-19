//! A row's preview, read on a worker.
//!
//! Reading a folder or a file means touching the disk: a drive that has gone to sleep or a
//! network share answers in seconds, and the frame that selects the row must not wait for it. The
//! read runs on `Latest`, so a newer selection supersedes a queued read and only the newest answer
//! lands. A picture is not read here: its bytes are decoded on the preview worker.

#[cfg(not(target_arch = "wasm32"))]
use super::archive::archived_preview_bytes;
use super::entry::{Preview, read_preview};
#[cfg(not(target_arch = "wasm32"))]
use super::preview::ZipSeek;
use crate::vfs as fs;
use rune::{Latest, Waker};
use std::path::PathBuf;

/// A finished read, with the row it read so a stale answer can be dropped.
pub(super) struct Read {
    pub(super) id: String,
    /// The preview to show, or `None` when there is nothing to show.
    pub(super) preview: Option<Preview>,
}

#[derive(Default)]
pub(super) struct Reader {
    jobs: Latest<Read>,
}

impl Reader {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    /// Counts a folder's entries. Counting reads the folder, so the pane says "Counting…" until
    /// the answer lands.
    pub(super) fn count(&mut self, id: &str, path: PathBuf) {
        self.jobs.request(id.to_owned(), move |id| Read {
            id,
            preview: fs::read_dir(&path)
                .ok()
                .map(|read| Preview::Folder(Some(read.count()))),
        });
    }

    /// Reads a file's size and a head of its bytes, and decides how to show them.
    pub(super) fn read(&mut self, id: &str, path: PathBuf) {
        self.jobs.request(id.to_owned(), move |id| Read {
            id,
            preview: read_preview(&path),
        });
    }

    /// Reads one text entry out of an archive: its listed size refuses an oversized entry
    /// before the archive is opened, and the bytes are fetched bounded by the preview
    /// limit where the read runs, off the frame thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn read_archived(
        &mut self,
        id: &str,
        file: PathBuf,
        source: String,
        seek: Option<ZipSeek>,
        size: u64,
    ) {
        self.jobs.request(id.to_owned(), move |id| Read {
            id,
            preview: archived_preview_bytes(&file, &source, seek, size),
        });
    }

    pub(super) fn take(&mut self) -> Option<Read> {
        self.jobs.take()
    }

    pub(super) fn cancel(&mut self) {
        self.jobs.cancel();
    }

    /// Whether a read is still in flight, so a test can wait for it.
    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.jobs.is_pending()
    }
}
