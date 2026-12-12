//! The `std::fs` shapes the app reads a listing through: metadata, file types and directory
//! entries, answered from the tree.

use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

pub struct Metadata {
    pub(super) is_dir: bool,
    pub(super) len: u64,
    pub(super) modified: SystemTime,
    pub(super) readonly: bool,
}

impl Metadata {
    pub fn is_dir(&self) -> bool {
        self.is_dir
    }

    pub fn is_file(&self) -> bool {
        !self.is_dir
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(self.modified)
    }

    pub fn created(&self) -> io::Result<SystemTime> {
        Ok(self.modified)
    }

    pub fn permissions(&self) -> Permissions {
        Permissions {
            readonly: self.readonly,
        }
    }

    pub fn file_type(&self) -> FileType {
        FileType {
            is_dir: self.is_dir,
        }
    }
}

pub struct Permissions {
    readonly: bool,
}

impl Permissions {
    pub fn readonly(&self) -> bool {
        self.readonly
    }
}

pub struct FileType {
    is_dir: bool,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.is_dir
    }

    pub fn is_file(&self) -> bool {
        !self.is_dir
    }

    /// The demo tree and shared folders hold no links.
    pub fn is_symlink(&self) -> bool {
        false
    }
}

pub struct DirEntry {
    pub(super) path: PathBuf,
    // Metadata snapshot taken from the item in `read_dir`, so `metadata()` and
    // `file_type()` answer without re-finding the item (a linear scan plus a
    // `normalize` allocation per row). Invariant: consumers read a `DirEntry`
    // synchronously in the same call stack that produced it — listing,
    // search, `folder_size` and completion all drain the iterator in a loop —
    // and the wasm tree is single-threaded behind a `RefCell`, so nothing can
    // mutate the item between the snapshot and its read.
    pub(super) is_dir: bool,
    pub(super) len: u64,
    pub(super) modified: SystemTime,
    pub(super) readonly: bool,
}

impl DirEntry {
    pub(super) fn from_item(item: &super::tree::Item) -> Self {
        DirEntry {
            path: item.path.clone(),
            is_dir: item.is_dir,
            len: item.len,
            modified: item.modified,
            readonly: item.readonly,
        }
    }

    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn file_name(&self) -> std::ffi::OsString {
        self.path
            .file_name()
            .map(ToOwned::to_owned)
            .unwrap_or_default()
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata {
            is_dir: self.is_dir,
            len: self.len,
            modified: self.modified,
            readonly: self.readonly,
        })
    }

    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(FileType {
            is_dir: self.is_dir,
        })
    }
}

pub struct ReadDir {
    pub(super) items: Vec<DirEntry>,
    pub(super) at: usize,
}

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.items.get(self.at)?;
        self.at += 1;
        Some(Ok(DirEntry {
            path: item.path.clone(),
            is_dir: item.is_dir,
            len: item.len,
            modified: item.modified,
            readonly: item.readonly,
        }))
    }
}
