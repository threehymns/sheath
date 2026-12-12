use crate::vfs;
#[cfg(not(target_arch = "wasm32"))]
use rune_tty::spawn_detached as spawn_reaped;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::Command;

// The folder and file named on the command line, or nothing when it names no place to open.
pub(super) fn start_location() -> Option<(PathBuf, Option<String>)> {
    let arg = rune::extra_args().iter().find(|a| !a.starts_with('-'))?;
    let path = absolute(PathBuf::from(arg));
    if vfs::is_file(&path) {
        let parent = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(root_dir);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Some((parent, Some(name)));
    }
    if vfs::is_dir(&path) {
        return Some((path, None));
    }
    None
}

pub(super) fn default_location() -> PathBuf {
    home_dir().unwrap_or_else(cwd)
}

/// `std::env::current_dir` panics on wasm; the web build's tree hangs from `/`.
fn cwd() -> PathBuf {
    #[cfg(target_arch = "wasm32")]
    {
        root_dir()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::current_dir().unwrap_or_else(|_| root_dir())
    }
}

pub(crate) fn absolute(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        cwd().join(&path)
    }
}

/// The closest folder at or above `path` that exists now. A folder a frontend remembered can be
/// gone by the next dialog, so a picker opens the nearest folder that survives rather than a
/// window stuck on a place that is no longer there.
pub(crate) fn nearest_folder(path: &Path) -> Option<PathBuf> {
    let mut candidate = if vfs::is_dir(path) {
        Some(path)
    } else {
        path.parent()
    };
    while let Some(probe) = candidate {
        if vfs::is_dir(probe) {
            return Some(probe.to_path_buf());
        }
        candidate = probe.parent();
    }
    None
}

/// A browser tab's home is the demo folder the web build seeds.
#[cfg(target_arch = "wasm32")]
pub fn home_dir() -> Option<PathBuf> {
    Some(vfs::home())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| vfs::is_dir(p))
}

/// `path` with its parent resolved and its leaf left as spelled: `/home/me/../me` reads as
/// `/home/me`, while a link named differently from its target stays a different leaf.
fn resolved_leaf(path: &Path) -> Option<PathBuf> {
    let leaf = path.file_name()?;
    let parent = path.parent()?;
    vfs::canonicalize(parent)
        .ok()
        .map(|parent| parent.join(leaf))
}

/// Whether `path` is the home folder, spelled however it came: resolved through the parent
/// and leaf above, so an equivalent spelling counts but a renamed-home alias does not.
/// The candidate's leaf always stays as spelled — a link that points at home is an alias
/// and stays renameable — while a symlinked `HOME` still protects the real directory it
/// names, by comparing that parent-resolved candidate against the canonical home.
pub fn is_home_path(path: &Path) -> bool {
    let Some(home) = home_dir() else {
        return false;
    };
    if matches!(
        (resolved_leaf(path), resolved_leaf(&home)),
        (Some(path), Some(home)) if path == home
    ) {
        return true;
    }
    if path == home.as_path() {
        return true;
    }
    let (Some(candidate), Ok(home)) = (resolved_leaf(path), vfs::canonicalize(&home)) else {
        return false;
    };
    if candidate == home {
        return true;
    }
    // A differently cased spelling of the same folder (a place stored as `/Users/alice`
    // for `/Users/Alice`) is home on a case-insensitive volume, whose lookup resolves the
    // leaf's real casing — but only when the leaf itself is no link: an alias keeps its
    // own name and stays renameable, case differences in the parent already resolved by
    // `resolved_leaf`, and on a case-sensitive volume the lookup simply fails.
    !vfs::is_symlink(&candidate)
        && matches!(vfs::canonicalize(&candidate), Ok(resolved) if resolved == home)
}

/// A browser tab's tree hangs from `/`.
#[cfg(target_arch = "wasm32")]
pub fn root_dir() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(not(target_arch = "wasm32"))]
pub fn root_dir() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/")
    }
    #[cfg(not(unix))]
    {
        home_dir()
            .and_then(|home| home.ancestors().last().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("C:\\"))
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn open_external(_path: &Path) -> Result<(), String> {
    Err("A browser tab can’t open files from the demo folder.".into())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn reveal_external(_path: &Path) -> Result<(), String> {
    Err("A browser tab has no file manager to reveal in.".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn open_external(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(path);
    spawn_reaped(command, &path.display().to_string())
}

/// Shows the item in the platform's file manager, with the item itself chosen where the platform
/// can do that.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn reveal_external(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.arg("-R").arg(path);
        return spawn_reaped(command, &path.display().to_string());
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        return spawn_reaped(command, &path.display().to_string());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // A folder opens directly; a file opens the folder that holds it.
        let target = if vfs::is_dir(path) {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        };
        let mut command = Command::new("xdg-open");
        command.arg(&target);
        spawn_reaped(command, &target.display().to_string())
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = path;
        Err("This platform has no file manager to reveal in.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::{nearest_folder, resolved_leaf};
    use std::fs;

    #[test]
    fn a_parent_resolves_but_the_leaf_is_left_as_spelled() {
        let dir = tempfile::tempdir().unwrap();
        let me = dir.path().join("me");
        fs::create_dir(&me).unwrap();
        let expected = fs::canonicalize(&me).unwrap();
        assert_eq!(
            resolved_leaf(&dir.path().join("me").join("..").join("me")),
            Some(expected.clone())
        );
        #[cfg(unix)]
        {
            // A link alias of the folder is a different leaf, never its target.
            std::os::unix::fs::symlink(&me, dir.path().join("alias")).unwrap();
            assert_eq!(
                resolved_leaf(&dir.path().join("alias")),
                Some(fs::canonicalize(dir.path()).unwrap().join("alias"))
            );
            assert_ne!(resolved_leaf(&dir.path().join("alias")), Some(expected));
        }
    }

    #[test]
    fn a_folder_that_has_gone_opens_the_nearest_one_that_has_not() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("notes.md"), "x").unwrap();

        assert_eq!(nearest_folder(&nested), Some(nested.clone()));
        assert_eq!(
            nearest_folder(&nested.join("notes.md")),
            Some(nested.clone()),
            "a file opens the folder that holds it"
        );
        assert_eq!(
            nearest_folder(&nested.join("gone").join("deeper")),
            Some(nested.clone()),
            "a folder that has gone opens its nearest surviving parent"
        );
        assert_eq!(
            nearest_folder(&dir.path().join("gone")),
            Some(dir.path().to_path_buf())
        );
    }
}
