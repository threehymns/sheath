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

/// Starts the platform launcher and waits a short bounded while for it to declare itself: the
/// unix launchers (`open`, `xdg-open`) exit promptly once they have handed the item over, and
/// fail just as promptly when nothing is registered to take it — so a launcher still running
/// when the wait runs out has done its handoff and is reaped detached, like every launch here,
/// while one that already exited badly is an error the caller can show. (Windows' `cmd /C
/// start` reports its own spawning, never the item's fate, so its status would mean nothing
/// and that launch stays detached.) Stdio is nulled, as the detached spawner's is: what its
/// children write must not land on the app's console.
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn spawn_bounded(
    mut command: Command,
    label: &str,
    wait: std::time::Duration,
) -> Result<(), String> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            let deadline = std::time::Instant::now() + wait;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => return Ok(()),
                    Ok(Some(status)) => {
                        return Err(format!("Couldn’t open {label}: {status}"));
                    }
                    Ok(None) if std::time::Instant::now() >= deadline => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                        return Ok(());
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(err) => return Err(format!("Couldn’t open {label}: {err}")),
                }
            }
        }
        Err(err) => Err(format!("Couldn’t open {label}: {err}")),
    }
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
    let label = path.display().to_string();
    #[cfg(unix)]
    let launched = spawn_bounded(command, &label, std::time::Duration::from_millis(750));
    #[cfg(not(unix))]
    let launched = spawn_reaped(command, &label);
    launched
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
    use super::nearest_folder;
    use std::fs;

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

    #[cfg(unix)]
    #[test]
    fn a_launcher_that_exits_badly_is_reported_and_one_still_running_is_handed_off() {
        use std::process::Command;
        use std::time::Duration;

        assert!(
            super::spawn_bounded(Command::new("true"), "thing", Duration::from_secs(2)).is_ok(),
            "a launcher that exits cleanly is a successful open"
        );
        let failure = super::spawn_bounded(Command::new("false"), "thing", Duration::from_secs(2))
            .unwrap_err();
        assert!(
            failure.contains("Couldn’t open thing"),
            "a launcher that exits badly says so at once: {failure}"
        );
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert!(
            super::spawn_bounded(slow, "thing", Duration::from_millis(50)).is_ok(),
            "a launcher still running past the wait has handed off and is left detached"
        );
    }
}
