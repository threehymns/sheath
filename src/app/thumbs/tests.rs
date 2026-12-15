//! Thumbnail tests: the whole window offered at once, and a decode asked
//! for before a cache was attached settling quietly until one is.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn wait_settled(thumbs: &Thumbs) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while thumbs.is_pending() {
        assert!(
            std::time::Instant::now() < until,
            "the decode did not settle in two seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A decode with no cache attached yields no picture and no error: it
/// settles quietly -- no wake, nothing landed, nothing remembered as
/// failed. Attaching a cache forgets the window, so asking again
/// decodes the picture for real, and a decode failure lands (waking)
/// and is remembered as failed.
#[test]
fn a_decode_with_no_cache_settles_quietly_and_attach_reasks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.svg");
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24" viewBox="0 0 32 24"><rect width="32" height="24" fill="#c82828"/></svg>"##,
    )
    .unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let key = Key::file(&path, meta.modified().ok(), meta.len(), THUMB_PIXELS);

    let wakes = Arc::new(AtomicUsize::new(0));
    let counting = wakes.clone();
    let mut thumbs = Thumbs::default();
    thumbs.set_waker(Arc::new(move || {
        counting.fetch_add(1, Ordering::Relaxed);
    }));
    thumbs.queue(std::slice::from_ref(&key), (0, 1, 0, 0));
    wait_settled(&thumbs);
    assert!(!thumbs.take(), "a quiet settle lands nothing to draw");
    assert_eq!(wakes.load(Ordering::Relaxed), 0, "and wakes nobody");
    assert!(
        !thumbs.done.contains_key(&key) && !thumbs.failed.contains(&key),
        "the picture is neither kept nor remembered as failed"
    );

    thumbs.attach(Arc::new(ImageCache::new(Arc::new(|| {}))));
    assert!(
        thumbs.window.is_none() && !thumbs.retry,
        "attaching forgets the window that was asked without a cache"
    );
    thumbs.queue(std::slice::from_ref(&key), (0, 1, 0, 0));
    wait_settled(&thumbs);
    assert!(thumbs.take(), "once attached, the picture lands");
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "with one wake");
    assert!(thumbs.done.contains_key(&key), "and is kept");

    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, b"\x89PNG\r\n\x1a\n").unwrap();
    let meta = std::fs::metadata(&broken).unwrap();
    let broken_key = Key::file(&broken, meta.modified().ok(), meta.len(), THUMB_PIXELS);
    thumbs.queue(std::slice::from_ref(&broken_key), (0, 1, 0, 0));
    wait_settled(&thumbs);
    assert!(thumbs.take(), "a failure still lands");
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "and wakes for it");
    assert!(
        thumbs.failed.contains(&broken_key),
        "remembered as failed, so it is not asked again every frame"
    );
}

// The pool is offered the whole window in one pass. Offering a dozen at a time made each
// batch wait for its slowest decode before the next could start, so a folder loaded at the
// batch rate rather than at the decoders' rate.
#[test]
fn the_whole_window_is_offered_at_once() {
    let pictures: Vec<Key> = (0..40)
        .map(|i| {
            Key::file(
                &std::env::temp_dir().join(format!("sheath-missing-{i}.png")),
                None,
                i as u64,
                THUMB_PIXELS,
            )
        })
        .collect();
    let mut thumbs = Thumbs::default();
    thumbs.queue(&pictures, (0, pictures.len(), 0, 0));
    assert_eq!(
        thumbs.pending.len() + thumbs.waiting.len(),
        pictures.len(),
        "every picture in the window is in flight before the first frame"
    );
}

/// Two pictures alike in path and size but differing only in a pre-epoch edit
/// time must fingerprint differently, or `request_thumbs` skips the second
/// as an unchanged window even though `Key` distinguishes the times.
#[test]
fn pre_epoch_mtimes_get_distinct_thumb_window_signatures() {
    use std::time::{Duration, UNIX_EPOCH};
    let seed = 0xcbf2_9ce4_8422_2325u64;
    let before_1s = UNIX_EPOCH - Duration::from_secs(1);
    let before_2s = UNIX_EPOCH - Duration::from_secs(2);
    // 100ns steps: the finest interval Windows `SystemTime` can represent, so
    // the sub-second cases stay distinct there (1ns/2ns would both round to
    // the epoch and rightly fingerprint alike).
    let before_100ns = UNIX_EPOCH - Duration::from_nanos(100);
    let before_200ns = UNIX_EPOCH - Duration::from_nanos(200);
    let after_1s = UNIX_EPOCH + Duration::from_secs(1);
    let after_2s = UNIX_EPOCH + Duration::from_secs(2);

    assert_ne!(
        mix_modified(seed, Some(before_1s)),
        mix_modified(seed, Some(before_2s)),
        "distinct pre-epoch times differ"
    );
    assert_ne!(
        mix_modified(seed, Some(before_100ns)),
        mix_modified(seed, Some(before_200ns)),
        "distinct pre-epoch sub-second times differ"
    );
    assert_ne!(
        mix_modified(seed, Some(before_1s)),
        mix_modified(seed, None),
        "a pre-epoch time is not the missing-time marker"
    );
    assert_ne!(
        mix_modified(seed, Some(before_2s)),
        mix_modified(seed, None),
        "nor is another pre-epoch time"
    );
    assert_ne!(
        mix_modified(seed, Some(after_1s)),
        mix_modified(seed, Some(after_2s)),
        "post-epoch controls still differ"
    );
    assert_ne!(
        mix_modified(seed, Some(after_1s)),
        mix_modified(seed, Some(before_1s)),
        "and differ from pre-epoch times"
    );
    assert_ne!(
        mix_modified(seed, Some(UNIX_EPOCH)),
        mix_modified(seed, None),
        "the epoch itself is not missing"
    );
}
