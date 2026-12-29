//! The config folder's disk access, kept apart from the store so `Store::poll` never reads a file.
//! A change the watcher reports is read and parsed on a worker thread, and only the finished
//! [`Readback`] reaches the store, in a later `poll`.

use crate::vfs as fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
    /// A hash of the text the stamp was taken with, `None` when no text was read (a
    /// metadata-only stamp, or a file that could not be read). Size and mtime alone miss
    /// a same-size rewrite inside one mtime tick, so `land` compares this too.
    pub hash: Option<u64>,
}

pub(super) fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some(Stamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        hash: None,
    })
}

/// A small stable hash of the file's text (FNV-1a), so two reads of the same bytes stamp
/// alike on every thread and run — unlike `DefaultHasher`, whose per-instance keys would
/// make equal texts hash differently. No new dependency for one comparison.
pub(super) fn text_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The stamp to record for `text`, given the metadata stamp taken before the read. A file
/// whose metadata could not be read still gets a text stamp, so a watcher that missed one
/// metadata call keeps comparing hashes instead of treating every later read as unchanged.
fn stamp_with_text(stamp: Option<Stamp>, text: &str) -> Stamp {
    let hash = Some(text_hash(text));
    match stamp {
        Some(mut stamp) => {
            stamp.hash = hash;
            stamp
        }
        None => Stamp {
            modified: None,
            len: text.len() as u64,
            hash,
        },
    }
}

/// One file as a worker found it: the stamp it had, and its text or why it couldn't be read.
pub(super) struct Readback {
    pub name: &'static str,
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
    pub text: std::io::Result<String>,
}

pub(super) fn read(name: &'static str, path: PathBuf) -> Readback {
    // The stamp comes first, so a write that lands mid-read is caught by the next read rather
    // than being recorded under an older stamp.
    let stamp = stamp_of(&path);
    let text = fs::read_to_string(&path);
    // The hash is of the text just read, on this worker: a rewrite that keeps the size and
    // the mtime still stamps differently from the text it replaced.
    let stamp = match &text {
        Ok(text) => Some(stamp_with_text(stamp, text)),
        Err(_) => stamp,
    };
    Readback {
        name,
        path,
        stamp,
        text,
    }
}

pub(super) fn read_all(wanted: Vec<(&'static str, PathBuf)>) -> Vec<Readback> {
    wanted
        .into_iter()
        .map(|(name, path)| read(name, path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_without_metadata_still_stamps_the_text() {
        let first = stamp_with_text(None, "settings {}\n");
        assert_eq!(first.len, 12);
        assert_eq!(first.hash, Some(text_hash("settings {}\n")));
        assert_eq!(first.modified, None);

        let changed = stamp_with_text(None, "settings { show-hidden #true }\n");
        assert_ne!(first, changed, "a rewrite still changes the text stamp");
    }

    #[test]
    fn a_read_with_metadata_keeps_its_metadata_and_adds_the_hash() {
        let meta = Stamp {
            modified: Some(SystemTime::UNIX_EPOCH),
            len: 9,
            hash: None,
        };
        let stamped = stamp_with_text(Some(meta), "a \"11111\"\n");
        assert_eq!(stamped.modified, meta.modified);
        assert_eq!(stamped.len, meta.len);
        assert_eq!(stamped.hash, Some(text_hash("a \"11111\"\n")));
    }
}
