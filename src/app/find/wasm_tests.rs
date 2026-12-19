//! Web Finder tests: the cached enumeration's lifecycle on a reload.

use super::{Finder, Supplement};
use std::path::PathBuf;

/// The web cache is the whole search, so a reload's `invalidate` drops
/// it outright and the next find re-enumerates the folder.
#[test]
fn web_invalidate_clears_the_cached_enumeration() {
    let root = PathBuf::from("/home/you");
    let mut finder = Finder {
        supplement: Some(Supplement {
            root: root.clone(),
            candidates: Vec::new(),
            truncated: false,
        }),
        ..Finder::default()
    };
    finder.invalidate(&root);
    assert!(finder.supplement.is_none(), "the reload dropped the cache");
}
