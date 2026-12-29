//! The app's filesystem, behind one module.
//!
//! Native builds are `std::fs`, re-exported unchanged, so every call site reads the disk exactly
//! as before. A browser tab has no filesystem, so the web build browses an in-memory tree: the
//! demo home folder, Sheath's own KDL files (hydrated from OPFS and written back there), and the
//! folders the user shares through the File System Access API.
//!
//! `Path::exists`, `is_dir` and `is_file` go straight to the operating system and cannot be
//! intercepted, so the app asks this module for those too.

#[cfg(not(target_arch = "wasm32"))]
pub use std::fs::*;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(target_arch = "wasm32")]
use std::io;
use std::path::Path;

/// Whether anything is at `path`.
pub fn exists(path: &Path) -> bool {
    metadata(path).is_ok()
}

/// Whether a name is taken at `path`, counting a dangling link: a candidate name a dangling
/// symlink already holds is not free, however dead the link is.
pub fn lexists(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::symlink_metadata(path).is_ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        metadata(path).is_ok()
    }
}

/// Whether `path` itself is a link, whatever it points at. A browser tab has no links.
pub fn is_symlink(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        false
    }
}

/// Where a link at `path` points, exactly as stored: relative targets stay relative, so a
/// copied tree keeps the shape it had. A browser tab has no links to read.
pub fn read_link(path: &Path) -> std::io::Result<std::path::PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read_link(path)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this platform has no links",
        ))
    }
}

/// Whether `source` and `destination` live on the same volume, reading the source's own
/// device without following a link at the source itself: a link to another volume still
/// copies as the link's volume dictates, while the destination folder's volume is the
/// real one it resolves to.
pub fn same_volume_from_link(source: &Path, destination: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::symlink_metadata(source), metadata(destination)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev(),
            _ => true,
        }
    }
    #[cfg(windows)]
    {
        fn root(path: &Path) -> Option<String> {
            path.components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
        }
        match (root(source), root(destination)) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(&b),
            _ => true,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        // The web build's two trees — the demo home and a shared folder — are different
        // stores however their paths spell, and a rename between them is a copy.
        fn tree(path: &Path) -> Option<String> {
            use std::path::Component;
            path.components().find_map(|c| match c {
                Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                _ => None,
            })
        }
        match (tree(source), tree(destination)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
    }
}

/// Whether `path` is a folder.
pub fn is_dir(path: &Path) -> bool {
    metadata(path).map(|meta| meta.is_dir()).unwrap_or(false)
}

/// Whether `path` is a file.
pub fn is_file(path: &Path) -> bool {
    metadata(path).map(|meta| meta.is_file()).unwrap_or(false)
}

/// Removes a file, or a folder and everything below it. The browser build has no system Trash,
/// so trashing an item there removes it from the tree.
#[cfg(target_arch = "wasm32")]
pub fn remove_all(path: &Path) -> io::Result<()> {
    if is_dir(path) {
        remove_dir_all(path)
    } else {
        remove_file(path)
    }
}

/// Native builds have no browser storage behind them, so the web hooks do nothing.
#[cfg(not(target_arch = "wasm32"))]
mod browser_hooks {
    use rune::Waker;
    use std::path::{Path, PathBuf};

    pub fn set_waker(_wake: Waker) {}

    pub fn take_dirty() -> bool {
        false
    }

    pub fn take_granted() -> Option<PathBuf> {
        None
    }

    pub fn take_error() -> Option<String> {
        None
    }

    #[allow(dead_code)]
    pub fn pick_folder() {}

    #[allow(dead_code)]
    pub fn is_granted(_path: &Path) -> bool {
        false
    }

    #[allow(dead_code)]
    pub fn invalidate(_path: &Path) {}

    #[allow(dead_code)]
    pub fn require_listed_subtree(_path: &Path) -> std::io::Result<()> {
        Ok(())
    }

    pub fn listing_pending(_path: &Path) -> bool {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use browser_hooks::*;
