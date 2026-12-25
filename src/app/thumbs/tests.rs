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
    let key = Key::file(
        &path,
        meta.modified().ok(),
        meta.len(),
        thumb_pixels(1.0),
        1.0,
    );

    let wakes = Arc::new(AtomicUsize::new(0));
    let counting = wakes.clone();
    let mut thumbs = Thumbs::default();
    thumbs.set_waker(Arc::new(move || {
        counting.fetch_add(1, Ordering::Relaxed);
    }));
    thumbs.queue(std::slice::from_ref(&key), (0, 1, 0));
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
    thumbs.queue(std::slice::from_ref(&key), (0, 1, 0));
    wait_settled(&thumbs);
    assert!(thumbs.take(), "once attached, the picture lands");
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "with one wake");
    assert!(thumbs.done.contains_key(&key), "and is kept");

    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, b"\x89PNG\r\n\x1a\n").unwrap();
    let meta = std::fs::metadata(&broken).unwrap();
    let broken_key = Key::file(
        &broken,
        meta.modified().ok(),
        meta.len(),
        thumb_pixels(1.0),
        1.0,
    );
    thumbs.queue(std::slice::from_ref(&broken_key), (0, 1, 0));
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
                thumb_pixels(1.0),
                1.0,
            )
        })
        .collect();
    let mut thumbs = Thumbs::default();
    thumbs.queue(&pictures, (0, pictures.len(), 0));
    assert_eq!(
        thumbs.pending.len() + thumbs.waiting.len(),
        pictures.len(),
        "every picture in the window is in flight before the first frame"
    );
}

#[test]
fn thumbnail_pixels_follow_the_device_scale() {
    assert_eq!(thumb_pixels(1.0), 48);
    assert_eq!(thumb_pixels(1.25), 60);
    assert_eq!(thumb_pixels(1.5), 72);
    assert_eq!(thumb_pixels(2.0), 96);
    assert_eq!(thumb_pixels(0.5), 48, "never below 1x");
    let path = std::env::temp_dir().join("sheath-scale.png");
    let one = Key::file(&path, None, 0, thumb_pixels(1.0), 1.0);
    let two = Key::file(&path, None, 0, thumb_pixels(2.0), 2.0);
    assert_eq!(one.pixels, 48);
    assert_eq!(two.pixels, 96);
    assert_ne!(one, two, "a scale change is a new thumbnail key");
}

#[test]
fn a_scale_change_drops_old_thumbnails_and_reasks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.svg");
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24" viewBox="0 0 32 24"><rect width="32" height="24" fill="#c82828"/></svg>"##,
    )
    .unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let one = Key::file(
        &path,
        meta.modified().ok(),
        meta.len(),
        thumb_pixels(1.0),
        1.0,
    );
    let two = Key::file(
        &path,
        meta.modified().ok(),
        meta.len(),
        thumb_pixels(2.0),
        2.0,
    );
    let mut thumbs = Thumbs::default();
    thumbs.attach(Arc::new(ImageCache::new(Arc::new(|| {}))));
    thumbs.queue(std::slice::from_ref(&one), (0, 1, 0));
    wait_settled(&thumbs);
    assert!(thumbs.take(), "the 1x thumbnail lands");
    assert!(thumbs.done.contains_key(&one));

    assert!(thumbs.set_scale(2.0), "the scale change is noticed");
    assert!(
        thumbs.done.is_empty() && thumbs.window.is_none(),
        "the old-scale thumbnail and window are dropped"
    );
    assert!(!thumbs.set_scale(2.0), "the same scale changes nothing");

    thumbs.queue(std::slice::from_ref(&two), (0, 1, 0));
    wait_settled(&thumbs);
    assert!(thumbs.take(), "the 2x thumbnail lands");
    assert!(thumbs.done.contains_key(&two));
    assert!(!thumbs.done.contains_key(&one));
}
