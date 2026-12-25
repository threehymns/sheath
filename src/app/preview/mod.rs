//! Picture previews, decoded at the size the inspector draws them.
//!
//! Rune's `ImageCache::file` decodes a raster at full resolution and builds a mip chain from
//! that, even when the caller asks for a small preview (the size only applies to SVG). A 12 MP
//! photo therefore costs ~0.4 s: ~120 ms decoding and ~280 ms in the mip chain. Here the decode
//! itself is limited to the preview size (JPEG by DCT scaling, PNG and the other rasters by
//! shrinking after decode) and the result is handed to Rune as RGBA, where its mip chain only
//! covers the small image. PNGs and JPEGs that already fit in the pane skip all of that and are
//! handed to Rune as they are; the other rasters, and AVIF/HEIC, are decoded here, since Rune
//! cannot read them.
//!
//! Decodes run through `Latest`, like folder scans: a newer selection supersedes a queued one
//! and a short debounce keeps a held arrow key from decoding every row on the way past. The
//! worker also waits for Rune's mips, so a preview lands ready to draw: the frame hook only
//! drains finished work, and the window never wakes for a handle that still paints nothing. The
//! last few previews are kept as image handles, so going back to one is instant.
//!
//! The decoders live in `decode`, and only the native build has them. A shared folder's pictures
//! are decoded by the browser at preview size, and the demo tree's by the browser's own codecs.

#[cfg(not(target_arch = "wasm32"))]
mod apk;
#[cfg(not(target_arch = "wasm32"))]
mod decode;
#[cfg(not(target_arch = "wasm32"))]
use decode::decode;
use rune::{Image, ImageCache, ImageId, Latest, Waker};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The inspector's picture area: 420 pt square, decoded at the device scale.
pub(crate) const PREVIEW_POINTS: f32 = 420.0;

/// The preview's longest side in device pixels at `scale`, never below 1x.
pub(crate) fn preview_pixels(scale: f32) -> u32 {
    (PREVIEW_POINTS * scale.max(1.0)).ceil() as u32
}
// Recent renders kept as decoded handles. At preview size each is a few megabytes.
const RECENT: usize = 6;
// A held arrow key selects faster than this; waiting it out decodes only the row it stops on.
const DEBOUNCE: Duration = Duration::from_millis(25);

/// Where an archived entry's bytes are read from, on the worker: the archive file on disk and
/// the entry's name as the archive itself stored it. No bytes travel with the key, so asking
/// for a preview reads nothing on the frame thread.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ArchiveSource {
    pub(super) file: PathBuf,
    pub(super) source: String,
    // For a ZIP entry, where its compressed bytes sit in the file, captured from the
    // central directory when the archive opened: the fetch seeks straight there
    // instead of re-parsing the whole directory per selection. `None` (a tar entry,
    // or a key built without the open archive) keeps the by-name fetch.
    pub(super) seek: Option<ZipSeek>,
}

/// Where one ZIP entry's compressed bytes sit in its file: the local header's
/// offset, the compressed span that follows it, and the compression method,
/// uncompressed size and CRC-32 the central directory declares for the
/// entry. The method travels with the sizes and CRC because they all come
/// from the central directory: a by-name read decodes by that method, and
/// the local header's method (which need not agree) must not pick a
/// different decoder for the same span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ZipSeek {
    pub(super) header: u64,
    pub(super) compressed: u64,
    pub(super) size: u64,
    pub(super) crc32: u32,
    pub(super) method: u16,
}

#[derive(Clone, Debug)]
pub(super) struct Key {
    pub(super) path: PathBuf,
    // An edited file has a new key, so an old preview is never shown for it. Time alone is not
    // enough — a rewrite stamps the same second often enough — so size is part of the identity
    // too: a same-time rewrite at a new size re-decodes instead of recalling the old render.
    pub(super) modified: Option<SystemTime>,
    pub(super) size: u64,
    pub(super) pixels: u32,
    // The device scale the decode was asked for, so Rune rasterizes SVGs at the same scale and
    // a scale change is a new key rather than a stale-resolution hit.
    pub(super) scale: f32,
    // An entry inside an archive has no path a decoder could read; this names where its bytes
    // are fetched from on the worker.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) archive: Option<ArchiveSource>,
}

impl Key {
    pub(super) fn file(
        path: &Path,
        modified: Option<SystemTime>,
        size: u64,
        pixels: u32,
        scale: f32,
    ) -> Key {
        Key {
            path: path.to_path_buf(),
            modified,
            size,
            pixels,
            scale: scale.max(1.0),
            archive: None,
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) fn archive(
        path: &Path,
        modified: Option<SystemTime>,
        size: u64,
        pixels: u32,
        scale: f32,
        archive: ArchiveSource,
    ) -> Key {
        Key {
            path: path.to_path_buf(),
            modified,
            size,
            pixels,
            scale: scale.max(1.0),
            archive: Some(archive),
        }
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        self.path == other.path
            && self.modified == other.modified
            && self.size == other.size
            && self.pixels == other.pixels
            && self.scale.to_bits() == other.scale.to_bits()
            && self.archive == other.archive
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.modified.hash(state);
        self.size.hash(state);
        self.pixels.hash(state);
        self.scale.to_bits().hash(state);
        self.archive.hash(state);
    }
}

/// A decoded preview, ready for a frame to draw. `image` is None when this app could not make
/// one and `error` says why.
pub(super) struct Finished {
    pub(super) key: Key,
    pub(super) image: Option<Image>,
    pub(super) error: Option<String>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) enum Decoded {
    Rgba {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    // SVG, or a format only Rune knows: let its image cache read and decode it.
    ViaRune(PathBuf),
    // SVG drawn from a package's vector icon, rasterized at the size it is asked for.
    Svg(Vec<u8>),
    Failed(String),
}

impl Decoded {
    /// Hand a decode to Rune's cache, waiting for its mips on this worker, so the landed image
    /// is ready to draw. `key.pixels` is the decode's longest side; the point size and scale
    /// handed to Rune are derived from it so SVGs rasterize at the same device resolution.
    /// Before `setup` there is nowhere to put the pixels, so the answer is empty: the caller
    /// asks again once the cache is attached.
    pub(super) fn into_image(
        self,
        cache: Option<&ImageCache>,
        key: &Key,
        handed: &HandedOffs,
    ) -> (Option<Image>, Option<String>) {
        match self {
            Decoded::Rgba {
                width,
                height,
                pixels: data,
            } => match cache {
                Some(cache) => (Some(settle(cache.rgba(width, height, data))), None),
                None => (None, None),
            },
            Decoded::ViaRune(path) => match cache {
                Some(cache) => {
                    let size_pt = key.pixels as f32 / key.scale;
                    // Rune keys `file` by path and pixel size alone, so handing it a rewritten
                    // file whose identity differs from a hand-off it still holds would recall
                    // the old picture. That hand-off takes the keyed-bytes route instead.
                    let stale = handed.lock().unwrap_or_else(|e| e.into_inner()).hand_off(
                        &path,
                        key.pixels,
                        key.size,
                        key.modified,
                    );
                    if stale && let Some(image) = stale_rune_image(cache, &path, key, size_pt) {
                        return (Some(settle(image)), None);
                    }
                    (Some(settle(cache.file(&path, size_pt, key.scale))), None)
                }
                None => (None, None),
            },
            Decoded::Svg(svg) => match cache {
                Some(cache) => (
                    Some(settle(cache.svg(
                        svg,
                        key.pixels as f32 / key.scale,
                        key.scale,
                    ))),
                    None,
                ),
                None => (None, None),
            },
            Decoded::Failed(error) => (None, Some(error)),
        }
    }
}

/// The hand-off for a `ViaRune` decode whose file was already handed to Rune's path-keyed
/// `file` cache at a different size or edit time: the file's bytes under a key derived from
/// that identity, which Rune has never held. `None` asks again as a file, as before — on the
/// web the pictures a path names are the page's own, unedited assets.
#[cfg(not(target_arch = "wasm32"))]
fn stale_rune_image(cache: &ImageCache, path: &Path, key: &Key, size_pt: f32) -> Option<Image> {
    decode::keyed_image(
        cache,
        path,
        keyed_id(path, key.size, key.modified),
        size_pt,
        key.scale,
    )
}

#[cfg(target_arch = "wasm32")]
fn stale_rune_image(cache: &ImageCache, path: &Path, key: &Key, size_pt: f32) -> Option<Image> {
    let _ = (cache, path, key, size_pt);
    None
}

/// Identities handed to Rune's path-keyed file cache, by path and pixel size — the two halves
/// of Rune's own key for a file. Shared with the workers that hand off, which are the ones that
/// decide: a preview's stale check must see the hand-offs its own earlier decodes made.
pub(super) type HandedOffs = Arc<Mutex<HandedOff>>;

/// How many handed-off files are remembered. Past this the oldest is forgotten and its next
/// hand-off goes by path again, which is only wrong if Rune still holds that file's old handle
/// and the file changed while forgotten.
const FILE_HANDOFF_LIMIT: usize = 4096;

#[derive(Default)]
pub(super) struct HandedOff {
    map: HashMap<(PathBuf, u32), (u64, Option<SystemTime>)>,
    order: VecDeque<(PathBuf, u32)>,
}

impl HandedOff {
    /// Record a hand-off by path, if this path and size were never handed off before, and say
    /// whether the identity being handed off differs from the one on record. A recorded
    /// identity is never replaced: Rune may still hold its handle, so a later identity must
    /// keep taking the keyed route rather than recalling that handle by path.
    fn hand_off(
        &mut self,
        path: &Path,
        pixels: u32,
        size: u64,
        modified: Option<SystemTime>,
    ) -> bool {
        let slot = (path.to_path_buf(), pixels);
        if let Some(kept) = self.map.get(&slot) {
            return handed_off_is_stale(Some(kept), size, modified);
        }
        self.map.insert(slot.clone(), (size, modified));
        self.order.push_back(slot);
        while self.map.len() > FILE_HANDOFF_LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.map.remove(&old);
        }
        false
    }
}

/// Whether an identity already handed off by path differs from the one now being handed off:
/// the same picture at the same size and edit time is not stale, and neither is the first
/// hand-off of a path and size, which Rune has nothing held for.
fn handed_off_is_stale(
    handed: Option<&(u64, Option<SystemTime>)>,
    size: u64,
    modified: Option<SystemTime>,
) -> bool {
    handed
        .is_some_and(|(kept_size, kept_modified)| *kept_size != size || *kept_modified != modified)
}

/// A deterministic key for a rewritten file's bytes, derived from its path, size and edit time
/// — everything that makes the rewrite a different picture here. Rune hashes the key again
/// under its own domain, so it never collides with a by-content or by-path entry.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn keyed_id(path: &Path, size: u64, modified: Option<SystemTime>) -> ImageId {
    fn mix(state: u64, chunk: u64) -> u64 {
        let mut z = state ^ chunk.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    let mut state = 0xcbf2_9ce4_8422_2325u64;
    let bytes = path.as_os_str().as_encoded_bytes();
    state = mix(state, bytes.len() as u64);
    for chunk in bytes.chunks(8) {
        let mut padded = [0u8; 8];
        padded[..chunk.len()].copy_from_slice(chunk);
        state = mix(state, u64::from_le_bytes(padded));
    }
    let (secs, nanos, present) = match modified {
        Some(at) => match at.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(span) => (span.as_secs(), span.subsec_nanos() as u64, 1),
            Err(err) => (
                u64::MAX - err.duration().as_secs(),
                err.duration().subsec_nanos() as u64,
                1,
            ),
        },
        None => (0, 0, 0),
    };
    state = mix(state, size);
    state = mix(state, secs);
    state = mix(state, nanos);
    state = mix(state, present);
    let mut id = [0u8; 32];
    for (lane, chunk) in id.chunks_mut(8).enumerate() {
        chunk.copy_from_slice(&mix(state, lane as u64 ^ 0xa076_1d64_78bd_642f).to_le_bytes());
    }
    id
}

/// Decode a file at a chosen longest side, for the thumbnails, which share the preview's
/// decoders but not its size. The key already carries the file's time and size, so a thumbnail
/// decode is the same identity the cache keeps it under.
pub(super) fn decode_at(key: &Key) -> Decoded {
    decode(key)
}

pub(super) struct Previewer {
    jobs: Latest<Finished>,
    recent: VecDeque<(Key, Image)>,
    // Shared with the app; the worker hands finished RGBA to it off the UI thread.
    cache: Option<Arc<ImageCache>>,
    handed: HandedOffs,
}

impl Default for Previewer {
    fn default() -> Self {
        Previewer {
            jobs: Latest::default().debounce(DEBOUNCE),
            recent: VecDeque::new(),
            cache: None,
            handed: Arc::new(Mutex::new(HandedOff::default())),
        }
    }
}

impl Previewer {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn attach(&mut self, cache: Arc<ImageCache>) {
        self.cache = Some(cache);
    }

    /// A kept render for this file, ready to draw now. Otherwise asks for a new one.
    pub(super) fn request(
        &mut self,
        path: &Path,
        modified: Option<SystemTime>,
        size: u64,
        scale: f32,
    ) -> Option<Image> {
        let key = Key::file(path, modified, size, preview_pixels(scale), scale);
        if let Some(image) = self.recall(&key) {
            // The kept handle is newer than anything still decoding.
            self.jobs.cancel();
            return Some(image);
        }
        // A shared folder's bytes only reach the page through the browser, which decodes the
        // picture itself; `take` lands its pixels once they arrive.
        #[cfg(target_arch = "wasm32")]
        if crate::vfs::request_preview(path, modified, size, key.pixels, key.scale) {
            self.jobs.cancel();
            return None;
        }
        let cache = self.cache.clone();
        let handed = self.handed.clone();
        self.jobs
            .request_opt(key, move |key| render(&key, cache.as_deref(), &handed));
        None
    }

    /// A preview of an entry inside an archive. The key names the archive file and the entry
    /// inside it, and the worker fetches the bytes there — the frame thread reads nothing, so
    /// a tar scanned from its start or a large entry decompressed cannot stall a frame. The
    /// entry's size rides on the key, so the worker can refuse an oversized entry before it
    /// opens the archive at all.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) fn request_archive(
        &mut self,
        path: &Path,
        modified: Option<SystemTime>,
        size: u64,
        scale: f32,
        archive: ArchiveSource,
    ) -> Option<Image> {
        let key = Key::archive(path, modified, size, preview_pixels(scale), scale, archive);
        if let Some(image) = self.recall(&key) {
            self.jobs.cancel();
            return Some(image);
        }
        let cache = self.cache.clone();
        let handed = self.handed.clone();
        self.jobs
            .request_opt(key, move |key| render(&key, cache.as_deref(), &handed));
        None
    }

    pub(super) fn take(&mut self) -> Option<Finished> {
        if let Some(finished) = self.jobs.take() {
            return Some(finished);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(decoded) = crate::vfs::take_preview() {
            let crate::vfs::Decoded {
                path,
                modified,
                size,
                max,
                scale,
                width,
                height,
                pixels,
                error,
            } = decoded;
            // The browser's answer carries the size the row listed when it asked, so the
            // key is that row's, as on the native paths.
            let key = Key::file(&path, modified, size, max, scale);
            let image = match (&error, self.cache.as_ref()) {
                (None, Some(cache)) => Some(settle(cache.rgba(width, height, pixels))),
                _ => None,
            };
            return Some(Finished { key, image, error });
        }
        None
    }

    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.jobs.is_pending()
    }

    pub(super) fn cancel(&mut self) {
        self.jobs.cancel();
    }

    pub(super) fn remember(&mut self, key: Key, image: Image) {
        if let Some(at) = self.recent.iter().position(|(kept, _)| *kept == key) {
            self.recent.remove(at);
        }
        self.recent.push_back((key, image));
        while self.recent.len() > RECENT {
            self.recent.pop_front();
        }
    }

    fn recall(&mut self, key: &Key) -> Option<Image> {
        let at = self.recent.iter().position(|(kept, _)| kept == key)?;
        let (key, image) = self.recent.remove(at)?;
        self.recent.push_back((key, image.clone()));
        Some(image)
    }
}

/// Decode a file exactly as a preview would, for the benchmarks. `Ok` carries the RGBA that
/// would be handed to Rune's cache.
#[cfg(test)]
pub(crate) fn bench_decode(path: &Path, max: u32) -> Result<(u32, u32, Vec<u8>), String> {
    match decode(&Key::file(path, None, 0, max, 1.0)) {
        Decoded::Rgba {
            width,
            height,
            pixels,
        } => Ok((width, height, pixels)),
        Decoded::Failed(error) => Err(error),
        Decoded::ViaRune(_) | Decoded::Svg(_) => Err("not a raster preview".into()),
    }
}

/// Decode and hand the result to Rune's cache, waiting for its mips on this worker. The landed
/// preview is therefore ready to draw, and the UI thread does no image work at all. A decode
/// with no picture and no error -- asked before a cache was attached -- returns `None`, so
/// `request_opt` settles it without landing or waking the window; a failure returns its
/// `Finished` with the error, and still lands. Asking again once a cache is attached (the
/// next selection of the file) decodes it for real.
fn render(key: &Key, cache: Option<&ImageCache>, handed: &HandedOffs) -> Option<Finished> {
    let (image, error) = decode(key).into_image(cache, key, handed);
    if image.is_none() && error.is_none() {
        return None;
    }
    Some(Finished {
        key: key.clone(),
        image,
        error,
    })
}

/// Block until Rune has built the handle's mips. On the web there is no blocking; the handle
/// lands pending, which this desktop app never hits.
pub(super) fn settle(image: Image) -> Image {
    #[cfg(not(target_arch = "wasm32"))]
    let _ = image.wait();
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_same_time_size_change_is_a_different_key() {
        let path = Path::new("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let pixels = preview_pixels(2.0);
        let before = Key::file(path, at, 100, pixels, 2.0);
        let same = Key::file(path, at, 100, pixels, 2.0);
        let resized = Key::file(path, at, 101, pixels, 2.0);
        assert_eq!(before, same);
        assert_ne!(
            before, resized,
            "a rewrite at the same time is a new picture"
        );
        let set: HashSet<Key> = [before.clone(), resized.clone()].into_iter().collect();
        assert_eq!(set.len(), 2, "both keys are kept apart in a cache");
        assert!(set.contains(&same));
    }

    #[test]
    fn preview_pixels_follow_the_device_scale() {
        assert_eq!(preview_pixels(1.0), 420);
        assert_eq!(preview_pixels(1.25), 525);
        assert_eq!(preview_pixels(1.5), 630);
        assert_eq!(preview_pixels(2.0), 840);
        assert_eq!(preview_pixels(0.5), 420, "never below 1x");
        let path = Path::new("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let one = Key::file(path, at, 100, preview_pixels(1.0), 1.0);
        let two = Key::file(path, at, 100, preview_pixels(2.0), 2.0);
        assert_eq!(one.pixels, 420);
        assert_eq!(two.pixels, 840);
        assert_eq!(one.scale, 1.0);
        assert_eq!(two.scale, 2.0);
    }

    #[test]
    fn a_scale_change_is_a_different_key() {
        let path = Path::new("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let one = Key::file(path, at, 100, preview_pixels(1.0), 1.0);
        let two = Key::file(path, at, 100, preview_pixels(2.0), 2.0);
        assert_ne!(one, two, "a scale change is a new decode");
        let same_pixels = Key::file(path, at, 100, 420, 2.0);
        assert_ne!(one, same_pixels, "the scale itself is part of the identity");
        let set: HashSet<Key> = [one.clone(), two.clone(), same_pixels]
            .into_iter()
            .collect();
        assert_eq!(set.len(), 3, "all three keys stay apart in a cache");
        assert!(set.contains(&one));
    }

    #[test]
    fn only_a_changed_identity_is_stale_for_a_path_hand_off() {
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let later = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(43));
        assert!(
            !handed_off_is_stale(None, 100, at),
            "the first hand-off of a path has nothing held for it"
        );
        assert!(
            !handed_off_is_stale(Some(&(100, at)), 100, at),
            "the same picture again is not stale"
        );
        assert!(
            handed_off_is_stale(Some(&(100, at)), 101, at),
            "a same-time rewrite at a new size is stale"
        );
        assert!(
            handed_off_is_stale(Some(&(100, at)), 100, later),
            "a resized-time rewrite at the same size is stale"
        );
        assert!(
            handed_off_is_stale(Some(&(100, None)), 100, at),
            "identity against no recorded time is stale"
        );
    }

    #[test]
    fn a_path_hand_off_is_recorded_once_and_never_replaced() {
        let path = Path::new("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let mut handed = HandedOff::default();
        assert!(
            !handed.hand_off(path, 96, 100, at),
            "the first hand-off is by path"
        );
        assert!(!handed.hand_off(path, 96, 100, at), "and so is its repeat");
        assert!(
            handed.hand_off(path, 96, 200, at),
            "a rewrite is stale against the recorded hand-off"
        );
        assert!(
            handed.hand_off(path, 96, 300, at),
            "a second rewrite is still stale: the recorded hand-off was never replaced, \
             so the by-path route is never taken for a rewritten file"
        );
        assert!(
            !handed.hand_off(path, 96, 100, at),
            "the recorded identity itself still goes by path"
        );
        assert!(
            !handed.hand_off(path, 840, 200, at),
            "another pixel size is another hand-off, as in Rune's own key"
        );
    }

    #[test]
    fn handed_off_paths_are_forgotten_oldest_first() {
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let mut handed = HandedOff::default();
        let first = PathBuf::from(format!("photo-{}.png", 0));
        for i in 0..=FILE_HANDOFF_LIMIT {
            handed.hand_off(&PathBuf::from(format!("photo-{i}.png")), 96, 100, at);
        }
        assert_eq!(handed.map.len(), FILE_HANDOFF_LIMIT);
        assert!(
            !handed.hand_off(&first, 96, 200, at),
            "the oldest hand-off was forgotten, so its path is handed off afresh"
        );
    }

    #[test]
    fn a_keyed_id_is_the_same_for_an_identity_and_differs_for_any_other() {
        let path = Path::new("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let id = keyed_id(path, 100, at);
        assert_eq!(id, keyed_id(path, 100, at), "an identity keeps its key");
        assert_ne!(id, keyed_id(path, 101, at), "a new size is a new key");
        assert_ne!(
            id,
            keyed_id(
                path,
                100,
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(43))
            ),
            "a new edit time is a new key"
        );
        assert_ne!(id, keyed_id(path, 100, None), "no edit time is its own key");
        assert_ne!(
            id,
            keyed_id(Path::new("other.png"), 100, at),
            "another path is another key"
        );
    }

    /// A small PNG goes to Rune by path (it fits the preview whole). Rewrite it at a new size
    /// with the same edit time and Rune's path-keyed cache still holds the first picture —
    /// the second hand-off must come back as the new picture, under a new key, and stay there.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_rewritten_png_handed_off_again_is_the_new_picture() {
        use image::codecs::png::PngEncoder;
        use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

        fn write_png(path: &Path, width: u32, height: u32, pixel: [u8; 4]) {
            let image = RgbaImage::from_pixel(width, height, Rgba(pixel));
            let file = std::fs::File::create(path).unwrap();
            PngEncoder::new(file)
                .write_image(image.as_raw(), width, height, ExtendedColorType::Rgba8)
                .unwrap();
        }

        let dir =
            std::env::temp_dir().join(format!("sheath-preview-stale-{}-png", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("photo.png");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let cache = ImageCache::new(Arc::new(|| {}));
        let handed: HandedOffs = Arc::new(Mutex::new(HandedOff::default()));

        write_png(&path, 64, 48, [200, 40, 40, 255]);
        let first_size = std::fs::metadata(&path).unwrap().len();
        let first_key = Key::file(&path, at, first_size, 96, 1.0);
        let (first, error) =
            Decoded::ViaRune(path.clone()).into_image(Some(&cache), &first_key, &handed);
        assert_eq!(error, None);
        let first = first.expect("the first picture handed off");
        assert_eq!(first.size(), Some([64, 48]));

        write_png(&path, 32, 64, [40, 90, 200, 255]);
        let second_size = std::fs::metadata(&path).unwrap().len();
        assert_ne!(second_size, first_size, "the rewrite really is a new size");
        let second_key = Key::file(&path, at, second_size, 96, 1.0);
        let (second, error) =
            Decoded::ViaRune(path.clone()).into_image(Some(&cache), &second_key, &handed);
        assert_eq!(error, None);
        let second = second.expect("the rewritten picture handed off");
        assert_eq!(
            second.size(),
            Some([32, 64]),
            "the rewrite is the new picture, not Rune's held handle for the path"
        );
        assert_ne!(second.id(), first.id(), "under a key Rune never held");

        let (again, error) =
            Decoded::ViaRune(path.clone()).into_image(Some(&cache), &second_key, &handed);
        assert_eq!(error, None);
        let again = again.expect("the rewritten picture handed off again");
        assert_eq!(again.size(), Some([32, 64]));
        assert_eq!(
            again.id(),
            second.id(),
            "the rewritten identity keeps its keyed hand-off"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A drawing rewritten likewise: the keyed route sizes it for the preview, as the
    /// by-path route did, rather than at the drawing's own size.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_rewritten_drawing_handed_off_again_is_the_new_picture_at_preview_size() {
        let dir =
            std::env::temp_dir().join(format!("sheath-preview-stale-{}-svg", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drawing.svg");
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let cache = ImageCache::new(Arc::new(|| {}));
        let handed: HandedOffs = Arc::new(Mutex::new(HandedOff::default()));

        let first_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100"><rect width="200" height="100" fill="#c82828"/></svg>"##;
        std::fs::write(&path, first_svg).unwrap();
        let first_size = std::fs::metadata(&path).unwrap().len();
        let first_key = Key::file(&path, at, first_size, 96, 1.0);
        let (first, error) =
            Decoded::ViaRune(path.clone()).into_image(Some(&cache), &first_key, &handed);
        assert_eq!(error, None);
        let first = first.expect("the first drawing handed off");
        assert_eq!(first.size(), Some([96, 48]), "sized for the preview");

        let second_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="200" viewBox="0 0 100 200"><!-- rewritten --><rect width="100" height="200" fill="#285ac8"/></svg>"##;
        std::fs::write(&path, second_svg).unwrap();
        let second_size = std::fs::metadata(&path).unwrap().len();
        assert_ne!(second_size, first_size, "the rewrite really is a new size");
        let second_key = Key::file(&path, at, second_size, 96, 1.0);
        let (second, error) =
            Decoded::ViaRune(path.clone()).into_image(Some(&cache), &second_key, &handed);
        assert_eq!(error, None);
        let second = second.expect("the rewritten drawing handed off");
        assert_eq!(
            second.size(),
            Some([48, 96]),
            "the rewrite at preview size, not Rune's held handle or the drawing's own"
        );
        assert_ne!(second.id(), first.id(), "under a key Rune never held");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A decode with no cache attached yields no picture and no error: it
    /// settles quietly, waking nobody and landing nothing. Once attached
    /// and asked again the picture lands with one wake, and a decode
    /// failure still lands with its error.
    #[test]
    fn a_decode_with_no_cache_settles_quietly_and_lands_once_attached() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.svg");
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48" viewBox="0 0 64 48"><rect width="64" height="48" fill="#c82828"/></svg>"##,
        )
        .unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let (modified, size) = (meta.modified().ok(), meta.len());

        let wakes = Arc::new(AtomicUsize::new(0));
        let counting = wakes.clone();
        let mut previewer = Previewer::default();
        previewer.set_waker(Arc::new(move || {
            counting.fetch_add(1, Ordering::Relaxed);
        }));
        let settled = |previewer: &Previewer| {
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while previewer.is_pending() {
                assert!(
                    std::time::Instant::now() < until,
                    "the decode did not settle in two seconds"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        };

        assert!(previewer.request(&path, modified, size, 1.0).is_none());
        settled(&previewer);
        assert_eq!(
            wakes.load(Ordering::Relaxed),
            0,
            "a quiet settle wakes nobody"
        );
        assert!(previewer.take().is_none(), "and lands nothing");

        previewer.attach(Arc::new(ImageCache::new(Arc::new(|| {}))));
        assert!(previewer.request(&path, modified, size, 1.0).is_none());
        settled(&previewer);
        let finished = previewer.take().expect("the attached decode lands");
        assert!(finished.image.is_some(), "with its picture");
        assert_eq!(finished.error, None);
        assert_eq!(wakes.load(Ordering::Relaxed), 1, "with one wake");

        let broken = dir.path().join("broken.png");
        std::fs::write(&broken, b"\x89PNG\r\n\x1a\n").unwrap();
        let meta = std::fs::metadata(&broken).unwrap();
        assert!(
            previewer
                .request(&broken, meta.modified().ok(), meta.len(), 1.0)
                .is_none()
        );
        settled(&previewer);
        let finished = previewer.take().expect("the failure lands");
        assert!(finished.image.is_none());
        assert!(
            finished.error.is_some(),
            "carrying why it could not decode: {:?}",
            finished.error
        );
        assert_eq!(
            wakes.load(Ordering::Relaxed),
            2,
            "and wakes for the failure"
        );
    }

    #[test]
    fn an_archived_key_is_known_by_its_source_too() {
        let path = Path::new("bundle.zip/photo.png");
        let pixels = preview_pixels(2.0);
        let one = Key::archive(
            path,
            None,
            10,
            pixels,
            2.0,
            ArchiveSource {
                file: PathBuf::from("a.zip"),
                source: "photo.png".into(),
                seek: None,
            },
        );
        let other_archive = Key::archive(
            path,
            None,
            10,
            pixels,
            2.0,
            ArchiveSource {
                file: PathBuf::from("b.zip"),
                source: "photo.png".into(),
                seek: None,
            },
        );
        assert_ne!(one, other_archive);
    }

    /// `into_image` hands Rune the point size and scale behind the key's pixel size, so an SVG
    /// rasterizes at the device resolution: 420 pt at 1x is 420 px, at 2x is 840 px.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn into_image_hands_rune_the_key_point_size_and_scale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.svg");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100"><rect width="200" height="100" fill="#c82828"/></svg>"##;
        std::fs::write(&path, svg).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let (modified, size) = (meta.modified().ok(), meta.len());
        let cache = ImageCache::new(Arc::new(|| {}));
        let handed: HandedOffs = Arc::new(Mutex::new(HandedOff::default()));

        for (scale, expected) in [(1.0, [420, 210]), (2.0, [840, 420])] {
            let key = Key::file(&path, modified, size, preview_pixels(scale), scale);
            let (image, error) =
                Decoded::ViaRune(path.clone()).into_image(Some(&cache), &key, &handed);
            assert_eq!(error, None);
            assert_eq!(
                image.expect("the drawing rasterized").size(),
                Some(expected),
                "Rune rasterizes at {scale}x"
            );

            let (image, error) =
                Decoded::Svg(svg.as_bytes().to_vec()).into_image(Some(&cache), &key, &handed);
            assert_eq!(error, None);
            assert_eq!(
                image.expect("the drawing rasterized").size(),
                Some(expected),
                "the SVG hand-off uses the same point size and scale at {scale}x"
            );
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn decode(key: &Key) -> Decoded {
    // Shared pictures are decoded by the browser, which `Previewer::request` asks first; this
    // only runs when that declined, so the browser is also the one that said no.
    if crate::vfs::is_granted(&key.path) {
        return Decoded::Failed("The browser could not preview that shared picture.".into());
    }
    // The browser fetches the demo tree's pictures itself and decodes them with its own
    // codecs, so they go to Rune's cache as a URL beside the page.
    Decoded::ViaRune(key.path.clone())
}
