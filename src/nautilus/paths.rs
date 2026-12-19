use std::path::{Path, PathBuf};

use super::scripts;

/// Whether this build has Nautilus to read extensions from.
pub fn supported() -> bool {
    cfg!(target_os = "linux")
}

/// The folders nautilus-python loads Python extensions from, in the order it tries them: the
/// user's data folder first, then each system data folder. Nautilus's own `extensions-4` folder
/// holds the nautilus-python bridge and compiled extensions, not the Python modules.
pub fn dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    dirs_in(home.as_deref(), data_home.as_deref(), &data_dirs)
}

pub(super) fn dirs_in(
    home: Option<&Path>,
    data_home: Option<&Path>,
    data_dirs: &str,
) -> Vec<PathBuf> {
    let data_dirs = if data_dirs.is_empty() {
        "/usr/local/share:/usr/share"
    } else {
        data_dirs
    };
    let mut roots = Vec::new();
    if let Some(root) = data_root(home, data_home) {
        roots.push(root);
    }
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            roots.push(path);
        }
    }
    roots
        .into_iter()
        .map(|root| root.join("nautilus-python").join("extensions"))
        .collect()
}

/// The user's data folder: `$XDG_DATA_HOME`, or `~/.local/share` when it is not set.
pub(super) fn data_root(home: Option<&Path>, data_home: Option<&Path>) -> Option<PathBuf> {
    data_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".local/share")))
}

/// The Python extension files Nautilus would load, in folder order with the first copy of a
/// name winning, the way a user extension shadows the system's.
pub(super) fn python_extensions(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "py") && path.is_file())
            .collect();
        files.sort();
        for file in files {
            let Some(name) = file.file_name() else {
                continue;
            };
            if seen.insert(name.to_owned()) {
                found.push(file);
            }
        }
    }
    found
}

/// How many extensions this machine has for the host to load, for the note the settings panel
/// shows when there are none.
pub fn installed() -> usize {
    python_extensions(&dirs()).len()
}

/// How many Nautilus Scripts this machine has, for the note the settings panel shows when there
/// are none.
pub fn installed_scripts() -> usize {
    scripts::installed()
}

/// python3 is the interpreter nautilus-python extensions already run under; without it there is
/// nothing to load them with.
#[cfg(not(target_arch = "wasm32"))]
pub fn python() -> Option<PathBuf> {
    if !supported() {
        return None;
    }
    python_in(&std::env::var_os("PATH")?)
}

/// The first usable `python3` on a PATH-like list, skipping files this user cannot execute.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn python_in(path: &std::ffi::OsStr) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    std::env::split_paths(path)
        .map(|dir| dir.join("python3"))
        .find(|candidate| candidate.is_file() && executable(candidate))
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn executable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated string, and `access` only reads it.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(all(not(unix), not(target_arch = "wasm32")))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(target_arch = "wasm32")]
pub fn python() -> Option<PathBuf> {
    None
}
