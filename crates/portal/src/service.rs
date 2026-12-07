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
        let parsed = read_options(options);
        let request = spec::request(method, &parsed, title, parent_window);
        // A `SaveFiles` request whose names are paths cannot be answered inside the folder the
        // user chooses; refuse it before opening a dialog that could only fail afterwards.
        if method == Method::SaveFiles
            && let Err(error) = spec::validate_names(&request.names)
        {
            eprintln!("sheath: {error}");
            return (spec::FAILED, HashMap::new());
        }
        // The picker reports the filter it settled on and the values it left its choices
        // holding in a file, because stdout is the paths and a second pipe would be more
        // machinery than this answer needs.
        let wants_report = (method != Method::SaveFiles && !request.filters.is_empty())
            || !request.choices.is_empty();
        let report = if wants_report {
            tempfile::Builder::new()
                .prefix("sheath-report-")
                .tempfile()
                .ok()
        } else {
            None
        };
        let mut request = request;
        if let Some(report) = &report {
            request.filter_out = Some(report.path().to_path_buf());
        }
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
        let complaints = complaints
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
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
            eprintln!("sheath: the picker exited with {status:?}");
        }
        // The picker's own warnings belong in the journal whether or not it succeeded: this is
        // the only place a portal-launched window can explain itself.
        if !complaints.is_empty() {
            eprintln!(
                "sheath: picker: {}",
                String::from_utf8_lossy(&complaints).trim_end()
            );
        }
        // A `SaveFiles` answered with a folder: the result is each requested name inside it,
        // in the order the request gave them. A request the user cancelled chose no folder, and
        // stays cancelled rather than failing for the folder it never had.
        let mut paths = answer.paths;
        if method == Method::SaveFiles && answer.response == spec::CHOSE {
            let Some(folder) = paths.first().cloned() else {
                eprintln!("sheath: the picker chose no folder to save into");
                return (spec::FAILED, HashMap::new());
            };
            match spec::save_files(&folder, &request.names) {
                Ok(joined) => paths = joined,
                Err(error) => {
                    eprintln!("sheath: {error}");
                    return (spec::FAILED, HashMap::new());
                }
            }
        }
        let report = report
            .as_ref()
            .and_then(|report| std::fs::read_to_string(report.path()).ok())
            .map(|text| spec::report(&text))
            .unwrap_or_default();
        let current_filter = if method == Method::SaveFiles || answer.response != spec::CHOSE {
            None
        } else {
            report.filter.and_then(|index| raw_filter(options, index))
        };
        // A cancelled or failed request chose no option either, so only a choice carries the
        // choices the dialog left holding values.
        let choices = if answer.response == spec::CHOSE {
            report.choices
        } else {
            Vec::new()
        };
        (answer.response, results(&paths, current_filter, &choices))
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

/// The `results` map of an answer: the chosen files as `file://` URIs, the filter the user
/// settled on when the picker reported one, and the value every choice was left holding.
fn results(
    paths: &[PathBuf],
    current_filter: Option<OwnedValue>,
    choices: &[(String, String)],
) -> HashMap<String, OwnedValue> {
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
    if let Some(filter) = current_filter {
        results.insert("current_filter".to_owned(), filter);
    }
    // The protocol's answer is `a(ss)`: one id and one selected value per choice the request
    // offered, in the order it offered them.
    if !choices.is_empty()
        && let Ok(value) = OwnedValue::try_from(Value::Array(Array::from(choices.to_vec())))
    {
        results.insert("choices".to_owned(), value);
    }
    results
}

/// One of the `filters` the frontend sent, untouched, so the answer names the same filter the
/// app offered rather than the picker's widened copy of it. A request that named only a
/// `current_filter` is answered with that one, which the picker reports at index 0.
fn raw_filter(options: &HashMap<String, OwnedValue>, index: usize) -> Option<OwnedValue> {
    let filters = options
        .get("filters")
        .and_then(|value| Vec::<OwnedValue>::try_from(value.clone()).ok())
        .unwrap_or_default();
    if filters.is_empty() {
        // A request that named only a `current_filter` offered that one filter, which the
        // picker reports at index 0.
        return options
            .get("current_filter")
            .filter(|_| index == 0)
            .cloned();
    }
    filters.get(index).cloned()
}

/// The portal's `a{sv}` options, as the picker understands them.
fn read_options(options: &HashMap<String, OwnedValue>) -> Options {
    Options {
        directory: flag(options.get("directory")),
        multiple: flag(options.get("multiple")),
        // `modal` defaults to yes: only a frontend that says `false` wants a dialog that does
        // not take the input of the window that asked.
        non_modal: options
            .get("modal")
            .and_then(|value| bool::try_from(value.clone()).ok())
            == Some(false),
        name: options
            .get("current_name")
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap_or_default(),
        // `current_file` is an `ay` like `current_folder`: a NUL-terminated path, not a URI.
        current_file: options.get("current_file").and_then(|value| {
            if let Ok(bytes) = Vec::<u8>::try_from(value.clone()) {
                let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
                return (!bytes.is_empty()).then(|| spec::path_from_bytes(bytes));
            }
            String::try_from(value.clone()).ok().map(PathBuf::from)
        }),
        filters: options
            .get("filters")
            .and_then(|value| Vec::<(String, Vec<(u32, String)>)>::try_from(value.clone()).ok())
            .unwrap_or_default(),
        current_filter: options
            .get("current_filter")
            .and_then(|value| <(String, Vec<(u32, String)>)>::try_from(value.clone()).ok()),
        accept_label: options
            .get("accept_label")
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap_or_default(),
        current_folder: options.get("current_folder").and_then(|value| {
            if let Ok(bytes) = Vec::<u8>::try_from(value.clone()) {
                let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
                return (!bytes.is_empty()).then(|| spec::path_from_bytes(bytes));
            }
            String::try_from(value.clone()).ok().map(PathBuf::from)
        }),
        // `files` is an `aay`: each file name is NUL-terminated bytes, not a string.
        files: options
            .get("files")
            .and_then(|value| Vec::<Vec<u8>>::try_from(value.clone()).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|bytes| {
                let name = bytes.strip_suffix(&[0]).unwrap_or(bytes.as_slice());
                spec::path_from_bytes(name)
            })
            .collect(),
        // `choices` is an `a(ssa(ss)s)`: an id, a label, the combo's own values and the value
        // the frontend wants selected first.
        choices: options
            .get("choices")
            .and_then(|value| {
                Vec::<(String, String, Vec<(String, String)>, String)>::try_from(value.clone()).ok()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|(id, label, values, selected)| spec::Choice {
                id,
                label,
                values,
                selected,
            })
            .collect(),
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
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use zbus::Connection;
    use zbus::zvariant::Structure;

    /// A session bus for one test, so no running desktop is needed.
    struct TestBus {
        child: Child,
        address: String,
        _config: tempfile::TempDir,
    }

    impl TestBus {
        fn start() -> Option<TestBus> {
            let config = tempfile::tempdir().ok()?;
            let path = config.path().join("bus.conf");
            std::fs::write(
                &path,
                "<busconfig>\n\
                 <type>session</type>\n\
                 <listen>unix:tmpdir=/tmp</listen>\n\
                 <auth>EXTERNAL</auth>\n\
                 <policy context=\"default\">\n\
                   <allow send_destination=\"*\" eavesdrop=\"true\"/>\n\
                   <allow eavesdrop=\"true\"/>\n\
                   <allow own=\"*\"/>\n\
                 </policy>\n\
                 </busconfig>\n",
            )
            .ok()?;
            let daemon = std::env::var_os("SHEATH_DBUS_DAEMON")
                .unwrap_or_else(|| OsString::from("dbus-daemon"));
            let mut child = Command::new(daemon)
                .arg(format!("--config-file={}", path.display()))
                .args(["--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            let mut address = String::new();
            BufReader::new(stdout).read_line(&mut address).ok()?;
            let address = address.trim().to_owned();
            (!address.is_empty()).then_some(TestBus {
                child,
                address,
                _config: config,
            })
        }
    }

    impl Drop for TestBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn connect(bus: &TestBus) -> Connection {
        async_io::block_on(async {
            Builder::address(bus.address.as_str())
                .expect("a private bus address")
                .build()
                .await
                .expect("a connection to the private bus")
        })
    }

    fn serve(connection: &Connection, exe: &Path) {
        async_io::block_on(async {
            connection
                .object_server()
                .at(
                    PATH,
                    Backend {
                        exe: exe.to_path_buf(),
                        connection: connection.clone(),
                    },
                )
                .await
                .expect("the FileChooser object");
        });
        // The object server's replies and incoming calls run on the connection's own executor;
        // a test that only awaits a reply does not otherwise tick it.
        let connection = connection.clone();
        std::thread::spawn(move || {
            async_io::block_on(async move {
                loop {
                    // `tick` sleeps until there is a task to run, so this is a driver, not a spin.
                    connection.executor().tick().await;
                }
            });
        });
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    fn handle(name: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!(
            "/org/freedesktop/portal/desktop/request/test/{name}"
        ))
        .unwrap()
    }

    /// A portal file filter, `(s a(us))`, as the frontend sends it.
    fn filter_value(label: &str, rows: &[(u32, &str)]) -> (String, Vec<(u32, String)>) {
        (
            label.to_owned(),
            rows.iter()
                .map(|(kind, glob)| (*kind, (*glob).to_owned()))
                .collect(),
        )
    }

    fn call(
        connection: &Connection,
        handle: &OwnedObjectPath,
        method: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let destination = connection.unique_name().unwrap().to_string();
        let reply = async_io::block_on(connection.call_method(
            Some(destination.as_str()),
            PATH,
            Some(INTERFACE),
            method,
            &(handle.clone(), "test.app", "", "A test dialog", options),
        ))
        .unwrap();
        reply.body().deserialize().unwrap()
    }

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
        let chosen = results(&[PathBuf::from("/tmp/a b.txt")], None, &[]);
        let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/a%20b.txt"]);
        assert!(
            results(&[], None, &[]).is_empty(),
            "a cancel carries no results"
        );
    }

    #[test]
    fn save_files_results_carry_every_name_in_the_chosen_folder() {
        let chosen = results(
            &[
                PathBuf::from("/tmp/out/a.txt"),
                PathBuf::from("/tmp/out/b c.txt"),
            ],
            None,
            &[],
        );
        let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/out/a.txt", "file:///tmp/out/b%20c.txt"]);
    }

    #[test]
    fn a_request_is_modal_and_names_no_current_file_unless_it_says_so() {
        let mut options = HashMap::new();
        let read = read_options(&options);
        assert!(
            !read.non_modal,
            "a request that says nothing about modality is modal"
        );
        assert!(read.current_file.is_none());
        assert!(read.choices.is_empty(), "and names no choices");

        options.insert(
            "modal".to_owned(),
            OwnedValue::try_from(Value::Bool(false)).unwrap(),
        );
        options.insert(
            "current_file".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(b"/tmp/report.pdf\0".to_vec()))).unwrap(),
        );
        let read = read_options(&options);
        assert!(
            read.non_modal,
            "the frontend asked for a dialog that lets go"
        );
        assert_eq!(
            read.current_file,
            Some(PathBuf::from("/tmp/report.pdf")),
            "the path's own bytes, without the NUL"
        );
    }

    #[test]
    fn a_requests_choices_keep_their_labels_values_and_start() {
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![
                (
                    "encoding".to_owned(),
                    "Encoding".to_owned(),
                    vec![
                        ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                        ("latin1".to_owned(), "Western".to_owned()),
                    ],
                    "latin1".to_owned(),
                ),
                (
                    "reencode".to_owned(),
                    "Reencode".to_owned(),
                    Vec::<(String, String)>::new(),
                    "false".to_owned(),
                ),
            ])))
            .unwrap(),
        );
        let read = read_options(&options);
        assert_eq!(
            read.choices,
            [
                spec::Choice {
                    id: "encoding".to_owned(),
                    label: "Encoding".to_owned(),
                    values: vec![
                        ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                        ("latin1".to_owned(), "Western".to_owned()),
                    ],
                    selected: "latin1".to_owned(),
                },
                spec::Choice {
                    id: "reencode".to_owned(),
                    label: "Reencode".to_owned(),
                    values: Vec::new(),
                    selected: "false".to_owned(),
                },
            ],
            "the frontend's controls reach the dialog as they were sent"
        );
    }

    #[test]
    fn a_choice_is_answered_with_its_id_and_the_value_it_holds() {
        let chosen = results(
            &[PathBuf::from("/tmp/a.txt")],
            None,
            &[
                ("encoding".to_owned(), "utf8".to_owned()),
                ("a b".to_owned(), "true".to_owned()),
            ],
        );
        let choices: Vec<(String, String)> =
            Vec::<(String, String)>::try_from(chosen["choices"].clone()).unwrap();
        assert_eq!(
            choices,
            [
                ("encoding".to_owned(), "utf8".to_owned()),
                ("a b".to_owned(), "true".to_owned()),
            ],
            "the protocol's a(ss) of ids and selected values"
        );
    }

    #[test]
    fn a_current_filter_sent_without_a_filters_list_is_the_answer() {
        let filter = filter_value("Docs", &[(0, "*.pdf")]);
        let mut options = HashMap::new();
        options.insert(
            "current_filter".to_owned(),
            OwnedValue::try_from(Value::Structure(Structure::from(filter.clone()))).unwrap(),
        );
        let reported = raw_filter(&options, 0).expect("the filter the frontend named");
        let reported: (String, Vec<(u32, String)>) = reported.try_into().unwrap();
        assert_eq!(reported, filter);
        assert!(
            raw_filter(&options, 1).is_none(),
            "the request offered no second filter"
        );
    }

    #[test]
    fn the_portal_contract_round_trips_over_a_session_bus() {
        let Some(bus) = TestBus::start() else {
            eprintln!("skipping: no dbus-daemon (set SHEATH_DBUS_DAEMON to one)");
            return;
        };
        let dir = tempfile::tempdir().unwrap();

        // An ordinary OpenFile answers the picker's chosen path.
        {
            let picker = script(
                dir.path(),
                "open.sh",
                "#!/bin/sh\nprintf '/tmp/chosen.txt\\0'\n",
            );
            let connection = connect(&bus);
            serve(&connection, &picker);
            let (response, results) =
                call(&connection, &handle("open"), "OpenFile", HashMap::new());
            assert_eq!(response, spec::CHOSE);
            let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
            assert_eq!(uris, ["file:///tmp/chosen.txt"]);
        }

        // Close cancels the pending dialog and leaves no results behind.
        {
            let picker = script(dir.path(), "close.sh", "#!/bin/sh\nexec sleep 30\n");
            let connection = connect(&bus);
            serve(&connection, &picker);
            let handle = handle("close");
            let destination = connection.unique_name().unwrap().to_string();
            let body = (
                handle.clone(),
                "test.app",
                "",
                "A test dialog",
                HashMap::<String, OwnedValue>::new(),
            );
            let call = connection.call_method(
                Some(destination.as_str()),
                PATH,
                Some(INTERFACE),
                "OpenFile",
                &body,
            );
            let close = async {
                async_io::Timer::after(Duration::from_millis(250)).await;
                connection
                    .call_method(
                        Some(destination.as_str()),
                        handle.clone(),
                        Some("org.freedesktop.impl.portal.Request"),
                        "Close",
                        &(),
                    )
                    .await
            };
            let (reply, closed) = async_io::block_on(futures_util::future::join(call, close));
            let reply = reply.unwrap();
            closed.unwrap();
            let (response, results): (u32, HashMap<String, OwnedValue>) =
                reply.body().deserialize().unwrap();
            assert_eq!(response, spec::CANCELLED);
            assert!(results.is_empty());
        }

        // The filter the picker settled on comes back as the filter the app sent, not the
        // picker's widened copy of it.
        {
            let picker = script(
                dir.path(),
                "filter.sh",
                "#!/bin/sh\n\
                 for arg in \"$@\"; do\n\
                   case \"$arg\" in\n\
                     --filter-out=*) printf '1' > \"${arg#--filter-out=}\" ;;\n\
                   esac\n\
                 done\n\
                 printf '/tmp/chosen.png\\0'\n",
            );
            let connection = connect(&bus);
            serve(&connection, &picker);
            let mut options = HashMap::new();
            options.insert(
                "filters".to_owned(),
                OwnedValue::try_from(Value::Array(Array::from(vec![
                    filter_value("Images", &[(0, "*.png")]),
                    filter_value("Docs", &[(0, "*.pdf")]),
                ])))
                .unwrap(),
            );
            options.insert(
                "current_filter".to_owned(),
                OwnedValue::try_from(Value::Structure(Structure::from(filter_value(
                    "Docs",
                    &[(0, "*.pdf")],
                ))))
                .unwrap(),
            );
            let (response, results) = call(&connection, &handle("filter"), "SaveFile", options);
            assert_eq!(response, spec::CHOSE);
            let chosen: (String, Vec<(u32, String)>) =
                <(String, Vec<(u32, String)>)>::try_from(results["current_filter"].clone())
                    .unwrap();
            assert_eq!(chosen.0, "Docs");
            assert_eq!(chosen.1, vec![(0, "*.pdf".to_owned())]);
        }

        // A `current_filter` sent without a `filters` list is the one filter the request offers,
        // and the answer names that filter as the frontend sent it.
        {
            let picker = script(
                dir.path(),
                "lone-filter.sh",
                "#!/bin/sh\n\
                 for arg in \"$@\"; do\n\
                   case \"$arg\" in\n\
                     --filter-out=*) printf '0' > \"${arg#--filter-out=}\" ;;\n\
                   esac\n\
                 done\n\
                 printf '/tmp/chosen.txt\\0'\n",
            );
            let connection = connect(&bus);
            serve(&connection, &picker);
            let mut options = HashMap::new();
            options.insert(
                "current_filter".to_owned(),
                OwnedValue::try_from(Value::Structure(Structure::from(filter_value(
                    "Docs",
                    &[(1, "application/pdf")],
                ))))
                .unwrap(),
            );
            let (response, results) =
                call(&connection, &handle("lone_filter"), "SaveFile", options);
            assert_eq!(response, spec::CHOSE);
            let chosen: (String, Vec<(u32, String)>) =
                <(String, Vec<(u32, String)>)>::try_from(results["current_filter"].clone())
                    .unwrap();
            assert_eq!(
                chosen,
                filter_value("Docs", &[(1, "application/pdf")]),
                "the answer keeps the MIME row the frontend sent, not the picker's globs"
            );
        }

        // A request's choices come back as the protocol's pairs: one id and one selected value
        // for every control the frontend offered.
        {
            let picker = script(
                dir.path(),
                "choices.sh",
                "#!/bin/sh\n\
                 for arg in \"$@\"; do\n\
                   case \"$arg\" in\n\
                     --filter-out=*) printf 'filter 2\\nchoice encoding\\tutf8\\nchoice reencode\\ttrue\\n' > \"${arg#--filter-out=}\" ;;\n\
                   esac\n\
                 done\n\
                 printf '/tmp/chosen.txt\\0'\n",
            );
            let connection = connect(&bus);
            serve(&connection, &picker);
            let mut options = HashMap::new();
            options.insert(
                "choices".to_owned(),
                OwnedValue::try_from(Value::Array(Array::from(vec![
                    (
                        "encoding".to_owned(),
                        "Encoding".to_owned(),
                        vec![
                            ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                            ("latin1".to_owned(), "Western".to_owned()),
                        ],
                        "latin1".to_owned(),
                    ),
                    (
                        "reencode".to_owned(),
                        "Reencode".to_owned(),
                        Vec::<(String, String)>::new(),
                        "false".to_owned(),
                    ),
                ])))
                .unwrap(),
            );
            let (response, results) = call(&connection, &handle("choices"), "OpenFile", options);
            assert_eq!(response, spec::CHOSE);
            let choices: Vec<(String, String)> =
                Vec::<(String, String)>::try_from(results["choices"].clone()).unwrap();
            assert_eq!(
                choices,
                [
                    ("encoding".to_owned(), "utf8".to_owned()),
                    ("reencode".to_owned(), "true".to_owned()),
                ],
                "the values the dialog was left holding, by the ids the request named"
            );
        }

        // A SaveFiles request the user cancels answers cancelled, not failed for the folder it
        // never chose.
        {
            let picker = script(dir.path(), "savefiles-cancel.sh", "#!/bin/sh\nexit 1\n");
            let connection = connect(&bus);
            serve(&connection, &picker);
            let mut options = HashMap::new();
            options.insert(
                "files".to_owned(),
                OwnedValue::try_from(Value::Array(Array::from(vec![b"a.txt\0".to_vec()]))).unwrap(),
            );
            let (response, results) = call(
                &connection,
                &handle("savefiles_cancel"),
                "SaveFiles",
                options,
            );
            assert_eq!(response, spec::CANCELLED);
            assert!(results.is_empty());
        }

        // SaveFiles joins each NUL-terminated name onto the chosen folder and numbers a name
        // that is already there rather than overwriting it.
        {
            let folder = tempfile::tempdir().unwrap();
            std::fs::write(folder.path().join("a.txt"), b"already here").unwrap();
            let picker = script(
                dir.path(),
                "savefiles.sh",
                &format!("#!/bin/sh\nprintf '%s\\0' '{}'\n", folder.path().display()),
            );
            let connection = connect(&bus);
            serve(&connection, &picker);
            let mut options = HashMap::new();
            options.insert(
                "files".to_owned(),
                OwnedValue::try_from(Value::Array(Array::from(vec![
                    b"a.txt\0".to_vec(),
                    b"b.txt\0".to_vec(),
                ])))
                .unwrap(),
            );
            let (response, results) = call(&connection, &handle("savefiles"), "SaveFiles", options);
            assert_eq!(response, spec::CHOSE);
            let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
            assert_eq!(
                uris,
                [
                    spec::file_uri(&folder.path().join("a (1).txt")),
                    spec::file_uri(&folder.path().join("b.txt")),
                ],
                "the existing name is numbered, not overwritten"
            );
        }
    }
}
