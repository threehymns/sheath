use std::ffi::{OsStr, OsString};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;

use async_process::{Child, Command};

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

#[derive(Clone, PartialEq, Eq)]
struct CachedDisplay {
    runtime: PathBuf,
    name: OsString,
}

#[derive(Default)]
pub(super) struct DisplayCache {
    entry: Mutex<Option<CachedDisplay>>,
}

impl DisplayCache {
    fn get(&self) -> Option<CachedDisplay> {
        self.entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn store_if_unchanged(
        &self,
        runtime: &Path,
        expected: Option<CachedDisplay>,
        scanned: Option<OsString>,
    ) -> Option<OsString> {
        let mut held = self
            .entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *held != expected {
            if let Some(cached) = held.as_ref()
                && cached.runtime.as_path() == runtime
            {
                return Some(cached.name.clone());
            }
            return scanned;
        }
        *held = scanned.as_ref().map(|name| CachedDisplay {
            runtime: runtime.to_path_buf(),
            name: name.clone(),
        });
        scanned
    }
}

pub(super) fn cached_display(runtime: &Path, cache: &DisplayCache) -> Option<OsString> {
    let seen = cache.get();
    if let Some(name) = cached_socket(runtime, cache) {
        return Some(name);
    }
    let picked = pick_display(runtime);
    cache.store_if_unchanged(runtime, seen, picked)
}

fn cached_socket(runtime: &Path, cache: &DisplayCache) -> Option<OsString> {
    let cached = cache.get()?;
    (cached.runtime.as_path() == runtime && UnixStream::connect(runtime.join(&cached.name)).is_ok())
        .then_some(cached.name)
}

pub(super) fn wayland_session(session: Option<&OsStr>, display: Option<&OsStr>) -> bool {
    // An empty variable names nothing: a unit starts a Wayland service with an empty `DISPLAY`
    // sometimes, and that must count the same as no `DISPLAY` at all.
    let session = session.filter(|kind| !kind.is_empty());
    let display = display.filter(|value| !value.is_empty());
    match session {
        Some(kind) => kind.to_str() == Some("wayland"),
        None => display.is_none(),
    }
}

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
