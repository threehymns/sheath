//! What browser work leaves behind for the next frame.
//!
//! Nothing on the render path waits for the browser: a request marks its path pending and the
//! answer lands here, where the `take_*` functions drain it. The waker draws the frame that shows
//! it.

use super::browser;
use super::grant::mount;
use super::with;
use rune::Waker;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

struct Grant {
    root: PathBuf,
    id: u32,
}

#[derive(Default)]
struct Decodes {
    queue: VecDeque<Decoded>,
    in_flight: BTreeSet<(PathBuf, u32, u32)>,
}

#[derive(Clone, Copy)]
enum DecodeKind {
    Preview,
    Thumbnail,
}

#[derive(Default)]
struct WebState {
    grants: Vec<Grant>,
    picked: Vec<PathBuf>,
    error: Option<String>,
    dirty: bool,
    wake: Option<Waker>,
    previews: Decodes,
    thumbnails: Decodes,
}

impl WebState {
    fn decodes(&mut self, kind: DecodeKind) -> &mut Decodes {
        match kind {
            DecodeKind::Preview => &mut self.previews,
            DecodeKind::Thumbnail => &mut self.thumbnails,
        }
    }
}

/// A picture from a shared folder, decoded by the browser at the requested pixel size and
/// scale. `size` is the file's size as the asking row listed it, so the answer keys as that
/// row's preview does.
pub struct Decoded {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub size: u64,
    pub max: u32,
    pub scale: f32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub error: Option<String>,
}

#[derive(Default)]
struct GrantRequests {
    next: u64,
    live: BTreeMap<(u32, String), u64>,
}

thread_local! {
    static STATE: RefCell<WebState> = RefCell::new(WebState::default());
    static GRANT_REQUESTS: RefCell<GrantRequests> = RefCell::new(GrantRequests::default());
}

/// The shared folder a path is in, and the path inside it, as the browser names it.
pub(super) fn grant_for(path: &Path) -> Option<(u32, String)> {
    STATE.with(|state| {
        let state = state.borrow();
        state
            .grants
            .iter()
            .filter(|grant| path == grant.root || path.starts_with(&grant.root))
            .max_by_key(|grant| grant.root.as_os_str().len())
            .map(|grant| {
                let rest = path.strip_prefix(&grant.root).unwrap_or(Path::new(""));
                (grant.id, rest.to_string_lossy().into_owned())
            })
    })
}

/// Remembers a folder the browser handed out, so paths inside it route to the browser.
pub(super) fn add_grant(root: PathBuf, id: u32) {
    STATE.with(|state| state.borrow_mut().grants.push(Grant { root, id }));
}

/// Starts a browser request for a granted folder or file, returning the token that identifies
/// it. A callback whose token is no longer live is stale.
pub(super) fn begin_grant_request(id: u32, path: &str) -> u64 {
    GRANT_REQUESTS.with(|requests| {
        let mut requests = requests.borrow_mut();
        requests.next += 1;
        let token = requests.next;
        requests.live.insert((id, path.to_owned()), token);
        token
    })
}

/// Whether a browser request for a granted path is still live.
pub(super) fn has_grant_request(id: u32, path: &str) -> bool {
    GRANT_REQUESTS.with(|requests| requests.borrow().live.contains_key(&(id, path.to_owned())))
}

/// Finishes the request for a granted path if `token` is still the live one, returning whether
/// the callback is current.
pub(super) fn finish_grant_request(id: u32, path: &str, token: u64) -> bool {
    GRANT_REQUESTS.with(|requests| {
        let mut requests = requests.borrow_mut();
        let key = (id, path.to_owned());
        if requests.live.get(&key) == Some(&token) {
            requests.live.remove(&key);
            true
        } else {
            false
        }
    })
}

/// Drops the in-flight request generations for a granted folder and everything below it, so
/// callbacks from before an invalidation land nowhere.
pub(super) fn cancel_grant_requests(id: u32, path: &str) {
    GRANT_REQUESTS.with(|requests| {
        requests
            .borrow_mut()
            .live
            .retain(|(request_id, request_path), _| {
                *request_id != id
                    || !(path.is_empty()
                        || request_path == path
                        || request_path
                            .strip_prefix(path)
                            .is_some_and(|rest| rest.starts_with('/')))
            });
    });
}

pub(super) fn wake() {
    if let Some(wake) = STATE.with(|state| state.borrow().wake.clone()) {
        wake();
    }
}

pub(super) fn touched() {
    STATE.with(|state| state.borrow_mut().dirty = true);
    wake();
}

/// Shows a browser error on the next frame.
pub(super) fn fail(error: String) {
    STATE.with(|state| state.borrow_mut().error = Some(error));
}

/// A write the browser finished. A failure shows in the app, and every shared listing is
/// dropped so the next frame asks the folder again instead of trusting the change.
pub(super) fn op_done(error: Option<String>) {
    if let Some(error) = error {
        fail(error);
        with(|tree| tree.listed.clear());
    }
    touched();
}

/// An OPFS save or removal the browser finished. A failure shows in the app, as a shared
/// folder write's does; there is no listing of Sheath's own files to drop. A success needs
/// no frame at all: it changed none of the folders on screen (navigation already reloads via
/// `show`, and settings changes change no listing), so marking dirty here only bought a
/// second full scan per save. A failure wakes the frame that drains the error.
pub(super) fn opfs_done(error: Option<String>) {
    if let Some(error) = error {
        fail(error);
        wake();
    }
}

/// The window's waker, so a browser read that lands later draws a frame.
pub fn set_waker(wake: Waker) {
    STATE.with(|state| state.borrow_mut().wake = Some(wake));
}

/// Whether browser work landed since the last frame.
pub fn take_dirty() -> bool {
    STATE.with(|state| std::mem::take(&mut state.borrow_mut().dirty))
}

/// Asks the browser to decode one shared picture at preview size. The pixels land in
/// `take_preview`; a second request for the same file at the same size and scale while the
/// first is in flight is ignored, while a scale change asks again.
pub fn request_preview(
    path: &Path,
    modified: Option<SystemTime>,
    size: u64,
    max: u32,
    scale: f32,
) -> bool {
    request_decode(DecodeKind::Preview, path, modified, size, max, scale)
}

/// A picture the browser finished decoding, waiting for the next frame to draw it.
pub fn take_preview() -> Option<Decoded> {
    STATE.with(|state| state.borrow_mut().previews.queue.pop_front())
}

/// Asks the browser to decode one shared picture at thumbnail size. The pixels land in
/// `take_thumbnail`, a queue of its own, so thumbnails and the inspector never steal each
/// other's answers; a second request for the same file at the same size and scale while the
/// first is in flight is ignored, while a scale change asks again.
pub fn request_thumbnail(
    path: &Path,
    modified: Option<SystemTime>,
    size: u64,
    max: u32,
    scale: f32,
) -> bool {
    request_decode(DecodeKind::Thumbnail, path, modified, size, max, scale)
}

/// A thumbnail the browser finished decoding, waiting for the next frame to draw it.
pub fn take_thumbnail() -> Option<Decoded> {
    STATE.with(|state| state.borrow_mut().thumbnails.queue.pop_front())
}

fn request_decode(
    kind: DecodeKind,
    path: &Path,
    modified: Option<SystemTime>,
    size: u64,
    max: u32,
    scale: f32,
) -> bool {
    let Some((id, rel)) = grant_for(path) else {
        return false;
    };
    if rel.is_empty() {
        return false;
    }
    let slot = (path.to_path_buf(), max, scale.to_bits());
    if !STATE.with(|state| {
        state
            .borrow_mut()
            .decodes(kind)
            .in_flight
            .insert(slot.clone())
    }) {
        return true;
    }
    let path = path.to_path_buf();
    browser::preview(id, &rel, max, move |result| {
        let decoded = decode_result(result, path, modified, size, max, scale);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let queue = state.decodes(kind);
            queue.in_flight.remove(&slot);
            queue.queue.push_back(decoded);
        });
        wake();
    });
    true
}

fn decode_result(
    result: browser::Previewed,
    path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
    max: u32,
    scale: f32,
) -> Decoded {
    match result {
        browser::Previewed::Rgba {
            width,
            height,
            pixels,
        } => Decoded {
            path,
            modified,
            size,
            max,
            scale,
            width,
            height,
            pixels,
            error: None,
        },
        browser::Previewed::Failed(error) => Decoded {
            path,
            modified,
            size,
            max,
            scale,
            width: 0,
            height: 0,
            pixels: Vec::new(),
            error: Some(error),
        },
    }
}

/// The folder the user shared, waiting for the next frame to open it.
pub fn take_granted() -> Option<PathBuf> {
    STATE.with(|state| state.borrow_mut().picked.pop())
}

/// Why the last folder request failed, waiting for the next frame to show it.
pub fn take_error() -> Option<String> {
    STATE.with(|state| state.borrow_mut().error.take())
}

/// Asks the browser for a folder; the answer lands in `take_granted`.
pub fn pick_folder() {
    browser::pick(|result| {
        match result {
            Ok(picked) => {
                let root = mount(picked);
                STATE.with(|state| state.borrow_mut().picked.push(root));
            }
            Err(error) => fail(error),
        }
        touched();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opfs_done_success_leaves_dirty_clear() {
        let _ = take_dirty();
        let _ = take_error();
        opfs_done(None);
        assert!(!take_dirty(), "an OPFS save must not mark the state dirty");
        assert_eq!(take_error(), None);
    }

    #[test]
    fn opfs_done_error_sets_error_not_dirty() {
        let _ = take_dirty();
        let _ = take_error();
        opfs_done(Some("no space".to_owned()));
        assert!(
            !take_dirty(),
            "an OPFS failure must not mark the state dirty"
        );
        assert_eq!(take_error().as_deref(), Some("no space"));
    }

    #[test]
    fn grant_request_generations_ignore_superseded_callbacks() {
        let first = begin_grant_request(7, "folder");
        let second = begin_grant_request(7, "folder");
        assert!(
            !finish_grant_request(7, "folder", first),
            "a superseded callback is stale"
        );
        assert!(
            finish_grant_request(7, "folder", second),
            "the live callback is current"
        );
        assert!(
            !finish_grant_request(7, "folder", second),
            "a finished token cannot finish twice"
        );
    }

    #[test]
    fn cancel_grant_requests_drops_the_subtree_only() {
        let folder = begin_grant_request(1, "folder");
        let child = begin_grant_request(1, "folder/child");
        let sibling = begin_grant_request(1, "folder2");
        let other_grant = begin_grant_request(2, "folder");
        cancel_grant_requests(1, "folder");
        assert!(!finish_grant_request(1, "folder", folder));
        assert!(!finish_grant_request(1, "folder/child", child));
        assert!(
            finish_grant_request(1, "folder2", sibling),
            "a sibling folder is not cancelled"
        );
        assert!(
            finish_grant_request(2, "folder", other_grant),
            "another grant is not cancelled"
        );
        let root = begin_grant_request(3, "a");
        cancel_grant_requests(3, "");
        assert!(!finish_grant_request(3, "a", root));
    }
}
