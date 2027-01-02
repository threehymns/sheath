//! The workspace's icon for a folder and for each file type.
//!
//! macOS has no icon theme: `NSWorkspace` returns the picture the Finder shows, from the
//! file's type and any custom icon its path carries. That image comes back as TIFF, which the
//! app's existing image decoders shrink to the size the rows and the inspector draw. A type
//! the workspace declines keeps the built-in glyph. The cache is keyed by path and
//! modification time, so a custom icon is kept, a replaced file misses the cache, and one
//! file's icon never stands in for another's.

use crate::app::Entry;
use image::ImageFormat;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSString;
use rune::{Image, ImageCache};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::IconPoll;

/// The size an icon is shrunk to: the inspector's 52 points at a little over one device pixel
/// each, which the list and the grid scale down from.
const ICON_PIXELS: u32 = 64;
/// The most path-keyed icons kept: browsing keeps the recent rows' custom icons and drops the
/// oldest entries and their image handles instead of growing for the app's lifetime.
const MAX_IMAGES: usize = 256;

#[derive(Clone, PartialEq, Eq, Hash)]
struct IconKey {
    path: PathBuf,
    is_dir: bool,
    modified: Option<SystemTime>,
}

#[derive(Default)]
pub struct SystemIcons {
    cache: Option<Arc<ImageCache>>,
    images: RefCell<HashMap<IconKey, Option<Image>>>,
    order: RefCell<VecDeque<IconKey>>,
    generation: Cell<u64>,
    enabled: bool,
}

impl SystemIcons {
    pub fn attach(&mut self, cache: Arc<ImageCache>) {
        self.cache = Some(cache);
    }

    pub fn sync(&mut self, enabled: bool, _wake: Option<rune::Waker>) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.invalidate();
        true
    }

    pub fn poll(&mut self, _now: std::time::Instant) -> IconPoll {
        IconPoll::default()
    }

    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    pub fn invalidate(&self) {
        self.images.borrow_mut().clear();
        self.order.borrow_mut().clear();
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    /// The workspace's picture for a row, if it has one for that folder or type.
    pub fn image(&self, entry: &Entry) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        let key = IconKey {
            path: entry.path.clone(),
            is_dir: entry.is_dir,
            modified: entry.modified,
        };
        if let Some(kept) = self.images.borrow().get(&key) {
            return kept.clone();
        }
        let image = draw(cache, &entry.path);
        let mut images = self.images.borrow_mut();
        let mut order = self.order.borrow_mut();
        if images.len() >= MAX_IMAGES
            && let Some(oldest) = order.pop_front()
        {
            images.remove(&oldest);
        }
        if images.insert(key.clone(), image.clone()).is_none() {
            order.push_back(key);
        }
        image
    }
}

fn draw(cache: &ImageCache, path: &Path) -> Option<Image> {
    let path = NSString::from_str(&path.to_string_lossy());
    let workspace = NSWorkspace::sharedWorkspace();
    let icon = workspace.iconForFile(&path);
    let tiff = icon.TIFFRepresentation()?;
    let decoded = image::load_from_memory_with_format(&tiff.to_vec(), ImageFormat::Tiff).ok()?;
    let decoded = decoded.thumbnail(ICON_PIXELS, ICON_PIXELS).into_rgba8();
    let (width, height) = decoded.dimensions();
    Some(cache.rgba(width, height, decoded.into_raw()))
}
