//! The picker child's session: how it is started, and the compositor its environment may
//! have lost.

use std::ffi::{OsStr, OsString};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// The picker for one request, with the session's compositor named if the environment lost it.
pub(super) fn spawn(
    exe: &Path,
    args: &[String],
    display_cache: &DisplayCache,
) -> Result<Child, String> {
    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A service the bus activates gets systemd's environment, which can hold `DISPLAY` without
    // `WAYLAND_DISPLAY`; the picker would then try X11 and die on a Wayland session. The socket
    // is looked for only when that session is Wayland's: an X11 session's runtime folder can
    // hold a nested compositor's socket, and that compositor is not the display asking.
    if let Some(display) = wayland_display(display_cache) {
        command.env("WAYLAND_DISPLAY", display);
    }
    command
        .spawn()
        .map_err(|error| format!("couldn’t start the picker: {error}"))
}

/// `WAYLAND_DISPLAY` for the picker, when the active session is Wayland's and the environment
/// did not leave it in place.
fn wayland_display(display_cache: &DisplayCache) -> Option<OsString> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    let session = std::env::var_os("XDG_SESSION_TYPE");
    let display = std::env::var_os("DISPLAY");
    if !wayland_session(session.as_deref(), display.as_deref()) {
        return None;
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    cached_display(Path::new(&runtime), display_cache)
}

/// The compositor socket resolved for one backend, held between picker spawns so a
/// bus-activated backend (whose environment lost `WAYLAND_DISPLAY` for good) does not rescan
/// the runtime folder for every dialog. The folder it was found in travels with the name, so
/// a socket from a folder that is no longer the runtime folder is never trusted.
pub(super) type DisplayCache = Mutex<Option<(PathBuf, OsString)>>;

/// The display for the next picker: the cached socket while something is still listening on
/// it, and a fresh scan of the runtime folder when it is not. A compositor restart renames
/// its socket and leaves the old name with nothing listening, so a failed connect is the
/// signal to scan again rather than naming a dead display. A folder with no listening
/// compositor caches nothing, so a compositor that starts later is still found.
pub(super) fn cached_display(runtime: &Path, cache: &DisplayCache) -> Option<OsString> {
    // The entry seen before scanning: at write-back, a different entry means a concurrent
    // spawn refreshed the cache while this one scanned, and its fresher socket must not be
    // clobbered by this scan's result.
    let seen = cached_entry(cache);
    if let Some(name) = cached_socket(runtime, cache) {
        return Some(name);
    }
    let picked = pick_display(runtime);
    let mut held = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *held != seen {
        if let Some((cached_runtime, name)) = held.as_ref() {
            if cached_runtime.as_path() == runtime {
                return Some(name.clone());
            }
        }
        return picked;
    }
    *held = picked
        .as_ref()
        .map(|name| (runtime.to_path_buf(), name.clone()));
    picked
}

/// The cache entry as it stands, cloned out from under the lock.
fn cached_entry(cache: &DisplayCache) -> Option<(PathBuf, OsString)> {
    let held = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    held.clone()
}

/// The cached socket for `runtime`, while a connect still reaches whatever is listening on
/// it. A socket from another runtime folder, or one nothing listens on any more, names no
/// display here and the caller scans. The entry is cloned under the lock and the guard
/// dropped before connecting, so a slow or refused connect never blocks another spawn
/// resolving its display through the cache.
fn cached_socket(runtime: &Path, cache: &DisplayCache) -> Option<OsString> {
    let (cached_runtime, name) = cached_entry(cache)?;
    (cached_runtime.as_path() == runtime && UnixStream::connect(runtime.join(&name)).is_ok())
        .then_some(name)
}

/// Whether the active session is a Wayland one, so a compositor may be looked for. logind names
/// the session in `XDG_SESSION_TYPE`; without that word, a session with no `DISPLAY` is the
/// Wayland one that lost both variables, while a `DISPLAY` names the X11 session whose runtime
/// folder may still hold a nested compositor's socket that this dialog does not belong on. The
/// cost is a Wayland session that runs XWayland and lost both variables: it looks exactly like
/// X11 and gets no socket, so the picker falls back to X11 rather than opening a stranger's
/// display.
pub(super) fn wayland_session(session: Option<&OsStr>, display: Option<&OsStr>) -> bool {
    match session {
        Some(kind) => kind.to_str() == Some("wayland"),
        None => display.is_none(),
    }
}

/// The compositor socket in a runtime folder: `wayland-*`, skipping the lock files, and taken
/// only when something is listening on it.
pub(super) fn pick_display(runtime: &Path) -> Option<OsString> {
    let mut names: Vec<OsString> = std::fs::read_dir(runtime)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name.starts_with("wayland-") && !name.ends_with(".lock")
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .find(|name| UnixStream::connect(runtime.join(name)).is_ok())
}
