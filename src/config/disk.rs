//! The config folder's disk access, kept apart from the store so `Store::poll` never reads a file.
//! A change the watcher reports is read and parsed on a worker thread, and only the finished
//! [`Readback`] reaches the store, in a later `poll`.

use super::State;
use crate::vfs as fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

impl State {
    /// The file this state keeps, so a caller holding the state can tell its own file
    /// from another's without rebuilding the path.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_ref().map(PathBuf::as_path)
    }
}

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

/// One file as a worker found it: the stamp it had, and its text or why it couldn't be read.
pub(super) struct Readback {
    pub name: &'static str,
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
    pub text: std::io::Result<String>,
}

/// The stamp and text of one file through a single open: the metadata comes from the open
/// handle before anything is read from it, so the stamp describes the file that was opened
/// even if a write lands mid-read. A file that cannot be opened keeps the error that refused
/// it — a missing file stamps as `None`, and any other failure (permission denied, say)
/// falls back to a metadata-only stamp, which a path stat can still take.
fn stamp_and_text(path: &Path) -> (Option<Stamp>, std::io::Result<String>) {
    #[cfg(target_arch = "wasm32")]
    {
        (stamp_of(path), fs::read_to_string(path))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Read as _;
        match std::fs::File::open(path) {
            Ok(mut file) => {
                let stamp = file.metadata().ok().map(|meta| Stamp {
                    modified: meta.modified().ok(),
                    len: meta.len(),
                    hash: None,
                });
                let mut text = String::new();
                match file.read_to_string(&mut text) {
                    Ok(_) => (stamp, Ok(text)),
                    Err(err) => (stamp, Err(err)),
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (None, Err(err)),
            Err(err) => (stamp_of(path), Err(err)),
        }
    }
}

pub(super) fn read(name: &'static str, path: PathBuf) -> Readback {
    // The stamp comes first, so a write that lands mid-read is caught by the next read rather
    // than being recorded under an older stamp.
    let (mut stamp, text) = stamp_and_text(&path);
    // The hash is of the text just read, on this worker: a rewrite that keeps the size and
    // the mtime still stamps differently from the text it replaced.
    if let (Some(stamp), Ok(text)) = (&mut stamp, &text) {
        stamp.hash = Some(text_hash(text));
    }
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
