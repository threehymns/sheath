//! The picker child's session: how it is started, and the compositor its environment may
//! have lost.

use std::ffi::{OsStr, OsString};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// The picker for one request, with the session's compositor named if the environment lost it.
pub(super) fn spawn(exe: &Path, args: &[String]) -> Result<Child, String> {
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
    if let Some(display) = wayland_display() {
        command.env("WAYLAND_DISPLAY", display);
    }
    command
        .spawn()
        .map_err(|error| format!("couldn’t start the picker: {error}"))
}

/// `WAYLAND_DISPLAY` for the picker, when the active session is Wayland's and the environment
/// did not leave it in place.
fn wayland_display() -> Option<OsString> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    let session = std::env::var_os("XDG_SESSION_TYPE");
    let display = std::env::var_os("DISPLAY");
    if !wayland_session(session.as_deref(), display.as_deref()) {
        return None;
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    pick_display(Path::new(&runtime))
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
