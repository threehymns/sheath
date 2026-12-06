//! The D-Bus half: registering the backend, running one picker per request, and answering.
//!
//! The interface the session calls is the one in `org.freedesktop.impl.portal.FileChooser.xml`:
//! each request method takes the request's handle object path, the app and window that asked, a
//! title and the portal's options, and answers with a response code and a results map once the
//! picker has closed. Cancelling arrives as `Close` on the handle object, which kills the window.
//!
//! The connection is the async one, and the picker is waited for with yields rather than a
//! blocking wait: the same connection must keep serving the `Close` that ends it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::zvariant::{Array, OwnedObjectPath, OwnedValue, Str, Value};
use zbus::{Connection, conn::Builder};

use crate::spec::{self, Method, Options};

use super::{INTERFACE, NAME, PATH};

/// The `FileChooser` object `xdg-desktop-portal` calls.
pub struct Backend {
    /// The binary each picker is a child of.
    exe: PathBuf,
    /// The connection this backend answers on, held from the moment the object is served.
    connection: Connection,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Backend {
    async fn open_file(
        &self,
        handle: OwnedObjectPath,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.begin(Method::OpenFile, handle, &title, &parent_window, &options)
            .await
    }

    async fn save_file(
        &self,
        handle: OwnedObjectPath,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.begin(Method::SaveFile, handle, &title, &parent_window, &options)
            .await
    }

    async fn save_files(
        &self,
        handle: OwnedObjectPath,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.begin(Method::SaveFiles, handle, &title, &parent_window, &options)
            .await
    }
}

impl Backend {
    /// Opens one picker for a request and waits for its window, because the interface answers in
    /// its reply rather than in a signal.
    async fn begin(
        &self,
        method: Method,
        handle: OwnedObjectPath,
        title: &str,
        parent_window: &str,
        options: &HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let options = read_options(options);
        let request = spec::request(method, &options, title, parent_window);
        let args = spec::child_args(&request);
        let mut child = match spawn(&self.exe, &args) {
            Ok(child) => child,
            Err(error) => {
                eprintln!("sheath: {error}");
                return (spec::FAILED, HashMap::new());
            }
        };
        let mut stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                eprintln!("sheath: the picker has no output pipe");
                return (spec::FAILED, HashMap::new());
            }
        };
        // Both pipes are drained while the picker runs: a long set of paths fills the output pipe
        // before the child exits, and the child would then wait for a reader that is itself
        // waiting for the child. The stderr read is kept for a picker that dies without a word.
        let output = std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = stdout.read_to_end(&mut buffer);
            buffer
        });
        let complaints = child.stderr.take().map(|mut stderr| {
            std::thread::spawn(move || {
                let mut buffer = Vec::new();
                let _ = stderr.read_to_end(&mut buffer);
                buffer
            })
        });
        let slot = Arc::new(Mutex::new(Some(child)));
        let closed = Arc::new(Mutex::new(false));
        let object = RequestObject {
            child: slot.clone(),
            closed: closed.clone(),
        };
        // A request whose object cannot be exported still gets a picker; only cancellation is
        // lost.
        if let Err(error) = self
            .connection
            .object_server()
            .at(handle.clone(), object)
            .await
        {
            eprintln!("sheath: couldn’t export the request at {handle}: {error}");
        }

        // Waited for with short yields: the pause grows to a ceiling, so an idle dialog checks
        // its window twenty times a second at most, and `Close` keeps getting through.
        let mut pause = Duration::from_millis(2);
        let status = loop {
            let finished = {
                let mut guard = match slot.lock() {
                    Ok(guard) => guard,
                    Err(_) => break None,
                };
                match guard.as_mut() {
                    None => Some(None),
                    Some(child) => match child.try_wait() {
                        Ok(Some(status)) => Some(status.code()),
                        Ok(None) => None,
                        Err(_) => Some(None),
                    },
                }
            };
            if let Some(code) = finished {
                break code;
            }
            async_io::Timer::after(pause).await;
            pause = (pause * 2).min(Duration::from_millis(50));
        };
        // The window is gone, so the readers are at their end and their buffers can be taken.
        let output = output.join().unwrap_or_default();
        let mut complaints = complaints.and_then(|reader| reader.join().ok());
        let cancelled = closed.lock().map(|closed| *closed).unwrap_or(false);

        let _ = self
            .connection
            .object_server()
            .remove::<RequestObject, _>(handle)
            .await;
        if cancelled {
            return (spec::CANCELLED, HashMap::new());
        }
        let answer = spec::outcome(status, &output);
        if answer.response == spec::FAILED {
            eprintln!(
                "sheath: the picker exited with {status:?}: {}",
                String::from_utf8_lossy(&complaints.take().unwrap_or_default()).trim()
            );
        }
        // A `SaveFiles` answered with a folder: the result is each requested name inside it,
        // in the order the request gave them.
        let mut paths = answer.paths;
        if method == Method::SaveFiles
            && let Some(folder) = paths.first().cloned()
        {
            paths = spec::save_files(&folder, &request.names);
        }
        (answer.response, results(&paths))
    }
}

/// The picker for one request, with the session's compositor named if the environment lost it.
fn spawn(exe: &Path, args: &[String]) -> Result<Child, String> {
    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A service the bus activates gets systemd's environment, which can hold `DISPLAY` without
    // `WAYLAND_DISPLAY`; the picker would then try X11 and die on a Wayland session.
    if let Some(display) = wayland_display() {
        command.env("WAYLAND_DISPLAY", display);
    }
    command
        .spawn()
        .map_err(|error| format!("couldn’t start the picker: {error}"))
}

/// The request object, so the frontend can cancel: `Close` kills the window and the request
/// answers with the cancelled response.
struct RequestObject {
    child: Arc<Mutex<Option<Child>>>,
    closed: Arc<Mutex<bool>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl RequestObject {
    fn close(&self) {
        if let Ok(mut closed) = self.closed.lock() {
            *closed = true;
        }
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
        }
    }
}

/// The `results` map of an answer: the chosen files as `file://` URIs.
fn results(paths: &[PathBuf]) -> HashMap<String, OwnedValue> {
    let mut results = HashMap::new();
    if paths.is_empty() {
        return results;
    }
    let uris: Vec<Str> = paths
        .iter()
        .map(|path| Str::from(spec::file_uri(path)))
        .collect();
    if let Ok(value) = OwnedValue::try_from(Value::Array(Array::from(uris))) {
        results.insert("uris".to_owned(), value);
    }
    results
}

/// The portal's `a{sv}` options, as the picker understands them.
fn read_options(options: &HashMap<String, OwnedValue>) -> Options {
    Options {
        directory: flag(options.get("directory")),
        multiple: flag(options.get("multiple")),
        name: options
            .get("current_name")
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap_or_default(),
        filters: options
            .get("filters")
            .and_then(|value| Vec::<(String, Vec<(u32, String)>)>::try_from(value.clone()).ok())
            .unwrap_or_default(),
        current_folder: options.get("current_folder").and_then(|value| {
            if let Ok(bytes) = Vec::<u8>::try_from(value.clone()) {
                let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
                return (!bytes.is_empty()).then(|| spec::path_from_bytes(bytes));
            }
            String::try_from(value.clone()).ok().map(PathBuf::from)
        }),
        files: options
            .get("files")
            .and_then(|value| Vec::<String>::try_from(value.clone()).ok())
            .unwrap_or_default(),
    }
}

fn flag(value: Option<&OwnedValue>) -> bool {
    value
        .and_then(|value| bool::try_from(value.clone()).ok())
        .unwrap_or(false)
}

/// `WAYLAND_DISPLAY` for the picker, when the session did not leave it in the environment.
fn wayland_display() -> Option<OsString> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    pick_display(Path::new(&runtime))
}

/// The compositor socket in a runtime folder: `wayland-*`, skipping the lock files, and taken
/// only when something is listening on it.
fn pick_display(runtime: &Path) -> Option<OsString> {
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

/// Serves the backend for as long as the bus keeps it: the first dialog starts it, and every one
/// after that finds it already here.
pub fn serve() -> Result<(), String> {
    async_io::block_on(async {
        serve_backend().await?;
        std::future::pending::<()>().await;
        Ok(())
    })
}

async fn serve_backend() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("couldn’t find this binary’s own path: {error}"))?;
    // The object is served before the name is owned: an activation's first call arrives as soon
    // as the name exists, and must find the interface already there.
    let connection = Builder::session()
        .map_err(|error| format!("no session bus: {error}"))?
        .build()
        .await
        .map_err(|error| format!("couldn’t reach the session bus: {error}"))?;
    connection
        .object_server()
        .at(
            PATH,
            Backend {
                exe,
                connection: connection.clone(),
            },
        )
        .await
        .map_err(|error| format!("couldn’t serve {INTERFACE}: {error}"))?;
    connection
        .request_name(NAME)
        .await
        .map_err(|error| format!("couldn’t own {NAME}: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn a_runtime_folder_without_a_compositor_names_no_display() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("wayland-0.lock"), b"").unwrap();
        assert_eq!(
            pick_display(dir.path()),
            None,
            "a lock file is not a socket"
        );
    }

    #[test]
    fn the_compositor_socket_in_the_runtime_folder_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let _listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        assert_eq!(pick_display(dir.path()), Some(OsString::from("wayland-1")));
    }

    #[test]
    fn the_results_carry_the_chosen_paths_as_file_uris() {
        let chosen = results(&[PathBuf::from("/tmp/a b.txt")]);
        let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/a%20b.txt"]);
        assert!(results(&[]).is_empty(), "a cancel carries no results");
    }

    #[test]
    fn save_files_results_carry_every_name_in_the_chosen_folder() {
        let chosen = results(&[
            PathBuf::from("/tmp/out/a.txt"),
            PathBuf::from("/tmp/out/b c.txt"),
        ]);
        let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/out/a.txt", "file:///tmp/out/b%20c.txt"]);
    }
}
