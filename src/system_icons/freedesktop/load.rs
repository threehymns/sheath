//! Background work for the freedesktop icon theme: discovering the chain and installing the
//! watcher, and reading icon files before Rune decodes them. Both run on the worker pool so a
//! slow theme source cannot hold up the frame; results land in `poll`.

use super::{ICON_PIXELS, SystemIcons, Theme, discover, watch};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rune::{Image, ImageCache, Latest};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// A theme discovered and a watcher opened on the worker, waiting for the poll to install it.
pub(super) struct Armed {
    themes: Vec<Theme>,
    watcher: Option<RecommendedWatcher>,
    pending: Arc<AtomicBool>,
}

/// One icon decoded on the worker, tagged with the generation that asked for it.
pub(super) struct IconJob {
    name: &'static str,
    epoch: u64,
    image: Option<Image>,
}

pub(super) type Arming = Latest<Armed>;
pub(super) type IconLoading = Latest<IconJob>;

/// The largest icon file read; a larger or non-regular file is treated as missing rather
/// than read on a worker without bound.
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;

impl SystemIcons {
    /// Discovers the theme chain and opens the watcher on the worker. The old watcher stays
    /// open until the result lands, and both share its pending flag, so a change during
    /// discovery or registration is not lost.
    pub(super) fn arm(&mut self) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let pending = self.watch.pending_flag();
        let inputs = self.inputs.clone();
        let job = Latest::new(wake.clone());
        job.request_opt((), move |()| {
            let targets = watch::Targets::new(&inputs, Vec::new());
            let mut watcher = watch::Watch::open(wake.clone(), targets.clone(), pending.clone());
            let themes = discover(&inputs);
            let dirs: Vec<PathBuf> = themes.iter().map(|theme| theme.dir.clone()).collect();
            let dirs = targets.set_theme_dirs(dirs);
            if let Some(watcher) = watcher.as_mut() {
                for dir in &dirs {
                    let _ = watcher.watch(dir, RecursiveMode::Recursive);
                }
            }
            Some(Armed {
                themes,
                watcher,
                pending,
            })
        });
        *self.arming.borrow_mut() = Some(job);
    }

    /// Installs an armed watcher and its discovered themes when it lands. `true` asks the
    /// frame to redraw with the new generation.
    pub(super) fn land_arming(&mut self) -> bool {
        let job = self.arming.borrow_mut().take();
        let Some(job) = job else {
            return false;
        };
        match job.take() {
            Some(armed) => {
                self.invalidate();
                *self.themes.borrow_mut() = armed.themes;
                self.scanned.set(true);
                let pending = self.watch.install(armed.watcher, armed.pending);
                if pending && let Some(wake) = &self.wake {
                    wake();
                }
                true
            }
            None if job.is_pending() => {
                *self.arming.borrow_mut() = Some(job);
                false
            }
            None => false,
        }
    }

    /// Starts reading and decoding one icon on the worker unless a job is already in flight.
    pub(super) fn request_icon(&self, name: &'static str, path: PathBuf, cache: Arc<ImageCache>) {
        if self.pending.borrow().contains_key(name) {
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let epoch = self.epoch.get();
        let job = Latest::new(wake);
        job.request_opt(name, move |name| {
            let image = read_bounded(&path).and_then(|bytes| {
                let image = cache.load_scaled(bytes, ICON_PIXELS, 1.0);
                image.wait().ok().map(|_| image)
            });
            Some(IconJob { name, epoch, image })
        });
        self.pending.borrow_mut().insert(name, job);
    }

    /// Takes finished icon jobs, keeping only those from the current generation. `true` asks
    /// the frame to redraw with the landed pictures.
    pub(super) fn land_icons(&self) -> bool {
        let jobs = std::mem::take(&mut *self.pending.borrow_mut());
        let current = self.epoch.get();
        let mut landed = false;
        for (name, job) in jobs {
            match job.take() {
                Some(done) => {
                    if done.epoch == current {
                        self.images.borrow_mut().insert(done.name, done.image);
                        landed = true;
                    }
                }
                None if job.is_pending() => {
                    self.pending.borrow_mut().insert(name, job);
                }
                None => {}
            }
        }
        if landed {
            self.generation.set(self.generation.get().wrapping_add(1));
        }
        landed
    }
}

/// Reads a regular icon file up to the size bound, refusing special files and oversized
/// pictures before opening them.
pub(super) fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ICON_BYTES {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.by_ref()
        .take(MAX_ICON_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_ICON_BYTES).then_some(bytes)
}
