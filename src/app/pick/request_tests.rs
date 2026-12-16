//! The cached picker request: the parse is worked out once, but its start is
//! settled against the disk on every read, so a folder deleted between the
//! launch's read and the app's read opens its surviving parent.

use super::{REQUEST, parse, request};

#[test]
fn a_cached_picker_start_is_settled_on_each_read() {
    // Nothing else in the test binary reads the cached request, so this test
    // owns filling it.
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let mut parsed = parse(&["--pick".to_owned()]).unwrap().unwrap();
    parsed.start = Some(nested.clone());
    assert!(
        REQUEST.set(Some(parsed)).is_ok(),
        "the cache is still empty"
    );
    assert_eq!(request().unwrap().start, Some(nested.clone()));

    std::fs::remove_dir(&nested).unwrap();
    assert_eq!(
        request().unwrap().start,
        Some(dir.path().to_path_buf()),
        "a start deleted after launch settles to the folder that survives it"
    );
}
