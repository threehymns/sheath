use crate::vfs;
#[cfg(all(not(target_arch = "wasm32"), not(unix)))]
use rune_tty::spawn_detached as spawn_reaped;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::Command;

pub(super) fn start_location() -> Option<(PathBuf, Option<String>)> {
    let arg = start_arg(rune::extra_args())?;
    let path = absolute(PathBuf::from(arg));
    // One stat decides file, folder or neither: asking twice would re-stat a sleeping
    // or network volume before the first frame.
    match vfs::metadata(&path) {
        Ok(meta) if meta.is_file() => {
            let parent = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(root_dir);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some((parent, Some(name)))
        }
        Ok(meta) if meta.is_dir() => Some((path, None)),
        _ => None,
    }
}

/// The place named on the command line: first word after `--`, else first non-flag.
fn start_arg(args: &[String]) -> Option<&str> {
    if let Some(separator) = args.iter().position(|arg| arg == "--") {
        return args.get(separator + 1).map(|s| s.as_str());
    }
    args.iter()
        .find(|arg| !arg.starts_with('-'))
        .map(|s| s.as_str())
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

/// The closest folder at or above `path` that exists now.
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

/// `path` with its parent resolved and its leaf left as spelled (a link alias stays itself).
fn resolved_leaf(path: &Path) -> Option<PathBuf> {
    let leaf = path.file_name()?;
    let parent = path.parent()?;
    vfs::canonicalize(parent)
        .ok()
        .map(|parent| parent.join(leaf))
}

/// Home's resolutions, cached under its env value (read every call; a different value
/// recomputes): `is_home_path` runs per frame while a place menu is open.
#[derive(Clone)]
struct HomeCache {
    key: PathBuf,
    home: Option<PathBuf>,
    resolved: Option<PathBuf>,
    canonical: Option<PathBuf>,
}

static HOME_CACHE: std::sync::Mutex<Option<HomeCache>> = std::sync::Mutex::new(None);

fn cached_home() -> Option<HomeCache> {
    #[cfg(target_arch = "wasm32")]
    let key = home_dir()?;
    #[cfg(not(target_arch = "wasm32"))]
    let key = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    let mut cache = HOME_CACHE.lock().ok()?;
    if cache.as_ref().is_some_and(|c| c.key == key) {
        return cache.clone();
    }
    let home = home_dir().filter(|h| h == &key);
    let entry = HomeCache {
        resolved: home.as_deref().and_then(resolved_leaf),
        canonical: home.as_ref().and_then(|h| vfs::canonicalize(h).ok()),
        home,
        key,
    };
    *cache = Some(entry.clone());
    Some(entry)
}

/// The home folder `cached_home` resolved, for rule preparation. A cached miss — `HOME`
/// named a folder that did not exist when first resolved — is dropped and re-resolved
/// here, so a config reload recovers a home that has since appeared; preparation is
/// parse-time, so the re-stat never reaches per-row matching.
pub fn cached_home_path() -> Option<PathBuf> {
    match cached_home() {
        Some(cached) if cached.home.is_some() => cached.home,
        _ => {
            if let Ok(mut cache) = HOME_CACHE.lock() {
                *cache = None;
            }
            cached_home().and_then(|cached| cached.home)
        }
    }
}

/// Whether `path` is home, spelled however it came: an equivalent spelling counts, but a
/// link alias stays renameable; a symlinked `HOME` protects its real directory below.
pub fn is_home_path(path: &Path) -> bool {
    let Some(cached) = cached_home() else {
        return false;
    };
    let Some(home) = cached.home else {
        return false;
    };
    let candidate = resolved_leaf(path);
    if matches!((&candidate, &cached.resolved), (Some(p), Some(h)) if p == h) {
        return true;
    }
    if path == home.as_path() {
        return true;
    }
    let (Some(candidate), Some(home)) = (candidate, cached.canonical) else {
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

/// Starts the launcher with a bounded wait (still running then: reaped detached; exited
/// badly: an error). Stdio is nulled, as the detached spawner's is.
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

/// A `file://` URI for a path, percent-encoded as the portal's are.
#[cfg(target_os = "linux")]
fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(*byte as char)
            }
            byte => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

#[cfg(target_os = "linux")]
fn show_uri(path: &Path) -> String {
    file_uri(&absolute(path.to_path_buf()))
}

/// Asks the session bus's file manager to show `path` selected (`ShowItems`); every refusal
/// is the silent `false` fallback. Bounded wait on a helper thread.
#[cfg(target_os = "linux")]
fn show_in_file_manager(path: &Path) -> bool {
    let uri = show_uri(path);
    let (sent, reply) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(show_items_at(None, &uri));
    });
    matches!(
        reply.recv_timeout(std::time::Duration::from_secs(2)),
        Ok(true)
    )
}

#[cfg(target_os = "linux")]
fn show_items_at(address: Option<&str>, uri: &str) -> bool {
    let connection = match address {
        Some(address) => zbus::blocking::connection::Builder::address(address)
            .and_then(|builder| builder.build()),
        None => zbus::blocking::Connection::session(),
    };
    let Ok(connection) = connection else {
        return false;
    };
    connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowItems",
            &(vec![uri.to_owned()], ""),
        )
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn reveal_external(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.arg("-R").arg(path);
        let label = path.display().to_string();
        return spawn_bounded(command, &label, std::time::Duration::from_millis(750));
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        return spawn_reaped(command, &path.display().to_string());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        #[cfg(target_os = "linux")]
        if show_in_file_manager(path) {
            return Ok(());
        }
        let target = if vfs::is_dir(path) {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        };
        let mut command = Command::new("xdg-open");
        command.arg(&target);
        let label = target.display().to_string();
        spawn_bounded(command, &label, std::time::Duration::from_millis(750))
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = path;
        Err("This platform has no file manager to reveal in.".into())
    }
}

#[cfg(test)]
mod tests;
