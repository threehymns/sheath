use std::path::Path;
#[cfg(test)]
use std::time::Duration;

use crate::app::preview::{Finished, preview_pixels};
use crate::app::{App, Preview};
use rune::Tx;

impl App {
    pub fn calculate_folder_size(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if !entry.is_dir {
            return;
        }
        let path = entry.path.clone();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(&path) {
            self.folder_size = self.archive_size(&inner);
            self.sizer.cancel();
            return;
        }
        self.sizer.request(&path);
    }

    /// A finished walk, if the folder it measured is still the one chosen.
    pub(crate) fn land_folder_size(&mut self, tx: &mut Tx) -> bool {
        let Some(total) = self.sizer.take() else {
            return false;
        };
        if self
            .selected_entry()
            .is_none_or(|entry| entry.path != total.path)
        {
            return false;
        }
        self.folder_size = Some((total.bytes, total.items));
        // Say the size once, at the landing: the inspector's text changing is the only
        // sign otherwise, and `take` spends the walk so this cannot repeat per frame.
        // The words mirror the inspector's row, floor included.
        if let Some(entry) = self.selected_entry() {
            let name = entry.name.clone();
            let size = crate::format::size(total.bytes);
            let size = if self.folder_size_incomplete() {
                format!("at least {size}")
            } else {
                size
            };
            tx.announce(
                format!("{name} size ready: {size} · {} items", total.items),
                rune::LiveRegion::Polite,
            );
        }
        true
    }

    /// Wait for the walk, then take its answer. Tests only: a window lands sizes in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_size(&mut self) -> bool {
        self.wait_out(|| self.sizer.is_pending(), "the folder's size");
        self.land_folder_size(&mut Tx::default())
    }

    /// Waits for a background answer, for the tests that read it in the same test. A worker that
    /// never answers fails the test instead of hanging the whole run.
    #[cfg(test)]
    fn wait_out(&self, pending: impl Fn() -> bool, what: &str) {
        for _ in 0..2_000 {
            if !pending() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("{what} did not finish in two seconds");
    }

    pub(crate) fn focus_id(&mut self, id: &str) {
        // A refresh focuses the row it already had. Keep the finished answer on screen while the
        // new read runs, so a reload does not flash "Reading…" over a preview that has not
        // changed; a selection that moves to another row still starts on its placeholder.
        let kept = (self.listing.focused() == Some(id))
            .then(|| self.preview.take())
            .flatten()
            .filter(|preview| !preview.pending());
        self.listing.focus(id);
        self.previewed = None;
        self.sync_focus_keeping(kept);
    }

    /// Bring the preview and folder size in line with the Listing's focused row. A mutation that
    /// left the same row focused costs nothing.
    pub(crate) fn sync_focus(&mut self) {
        self.sync_focus_keeping(None);
    }

    fn sync_focus_keeping(&mut self, kept: Option<Preview>) {
        let focus = self.listing.focused().map(str::to_owned);
        if kept.is_none() && focus == self.previewed {
            return;
        }
        self.previewed = focus.clone();
        self.sizer.cancel();
        // A read for the row before this refresh must not land over the preview this one keeps.
        self.reads.cancel();
        self.folder_size = None;
        let found = focus
            .as_deref()
            .and_then(|id| self.listing.find(id))
            .map(|e| {
                (
                    e.path.clone(),
                    e.modified,
                    e.is_dir,
                    e.size,
                    e.is_image,
                    e.is_apk,
                )
            });
        let fresh = match (&found, focus.as_deref()) {
            (Some((path, _, is_dir, _, is_image, is_apk)), Some(id)) => {
                self.row_preview(id, path, *is_dir, *is_image, *is_apk)
            }
            _ => None,
        };
        self.preview = match kept {
            Some(kept) if fresh.as_ref().is_some_and(Preview::pending) => Some(kept),
            _ => fresh,
        };
        self.preview_error = None;
        let scale = self.image_scale();
        self.preview_image = match (&self.preview, &found) {
            (Some(Preview::Image), Some((path, modified, _, size, _, _))) => {
                let (path, modified, size) = (path.clone(), *modified, *size);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    match self.archive_inner(&path) {
                        Some(inner) => match self.archived_picture(&path, &inner, modified, size) {
                            Ok(image) => image,
                            Err(error) => {
                                self.preview_error = Some(error);
                                None
                            }
                        },
                        None => self.previews.request(&path, modified, size, scale),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.previews.request(&path, modified, size, scale)
                }
            }
            _ => {
                self.previews.cancel();
                None
            }
        };
    }

    /// Re-asks for the selected picture at the current device scale, keeping any picture
    /// already on screen until the new-resolution decode lands.
    pub(crate) fn refresh_preview_for_scale(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if !(entry.is_image || entry.is_apk) {
            return;
        }
        let (path, modified, size) = (entry.path.clone(), entry.modified, entry.size);
        let scale = self.image_scale();
        self.previews.cancel();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(&path) {
            match self.archived_picture(&path, &inner, modified, size) {
                Ok(Some(image)) => self.preview_image = Some(image),
                Ok(None) => {}
                Err(error) => {
                    self.preview_image = None;
                    self.preview_error = Some(error);
                }
            }
            return;
        }
        if let Some(image) = self.previews.request(&path, modified, size, scale) {
            self.preview_image = Some(image);
        }
    }

    /// The preview a row starts with. Reading a folder or a file means touching the disk, and a
    /// drive that has gone to sleep answers that in seconds, so the read is asked for on a worker
    /// and lands in `land_read`; the pane says "Counting…" or "Reading…" until then. An archive's
    /// folder counts are already in memory, a picture's bytes are decoded on the preview
    /// worker, and a text entry is read on the reader worker like a file on disk.
    fn row_preview(
        &mut self,
        id: &str,
        path: &Path,
        is_dir: bool,
        is_image: bool,
        is_apk: bool,
    ) -> Option<Preview> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(path) {
            if is_dir || is_image || is_apk {
                return self.archived_preview(&inner, is_dir, is_image, is_apk);
            }
            return match self.archived_text_source(&inner) {
                Some((file, source, size)) => {
                    self.reads.read_archived(id, file, source, size);
                    Some(Preview::Reading)
                }
                None => None,
            };
        }
        if is_dir {
            self.reads.count(id, path.to_path_buf());
            return Some(Preview::Folder(None));
        }
        // An APK's preview is its launcher icon, decoded like a picture's from its bytes.
        if is_image || is_apk {
            return Some(Preview::Image);
        }
        self.reads.read(id, path.to_path_buf());
        Some(Preview::Reading)
    }

    /// Takes a preview when the read lands, dropping an answer for a row the window has already
    /// left.
    pub(crate) fn land_read(&mut self) -> bool {
        let Some(read) = self.reads.take() else {
            return false;
        };
        if self.listing.focused() != Some(read.id.as_str()) {
            return false;
        }
        self.preview = read.preview;
        true
    }

    /// Waits for the read a selection started, for the tests that look at the preview in the
    /// same test. A window lands it in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_read(&mut self) {
        self.wait_out(|| self.reads.is_pending(), "the preview");
        self.land_read();
    }

    /// A finished preview, if it is still the picture on screen. It arrives decoded and mipped,
    /// so the frame that lands it can draw it straight away.
    pub(crate) fn land_preview(&mut self) -> bool {
        let Some(finished) = self.previews.take() else {
            return false;
        };
        // The answer must be for the file now on screen, as it stands now: same path, edit
        // time, size, and device scale. A size of 0 is the web build's unknown-size sentinel —
        // the browser's decoded answers carry no size — so only there is the size left
        // unchecked.
        let scale = self.image_scale();
        let pixels = preview_pixels(scale);
        let still_current = self.selected_entry().is_some_and(|entry| {
            entry.path == finished.key.path
                && entry.modified == finished.key.modified
                && (finished.key.size == 0 || entry.size == finished.key.size)
                && finished.key.pixels == pixels
                && finished.key.scale == scale
        });
        if !still_current {
            return false;
        }
        let Finished { key, image, error } = finished;
        match image {
            Some(image) => {
                self.preview_error = None;
                self.preview_image = Some(image.clone());
                self.previews.remember(key, image);
            }
            None => {
                if let Some(error) = error {
                    self.preview_image = None;
                    self.preview_error = Some(error);
                } else {
                    // Nothing was set (a decode asked for before a cache
                    // was attached, on a path `request_opt` does not cover):
                    // landing it asks for no redraw.
                    return false;
                }
            }
        }
        true
    }

    /// Wait for the worker, then take its answer. Tests only: a window lands previews in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_preview(&mut self) -> bool {
        self.sync_image_scale();
        self.wait_out(|| self.previews.is_pending(), "the picture");
        self.land_preview()
    }

    /// Wait for the preview worker without landing its answer, for tests that inspect whether
    /// `land_preview` accepts it.
    #[cfg(test)]
    pub(crate) fn wait_preview(&self) {
        self.wait_out(|| self.previews.is_pending(), "the picture");
    }
}
