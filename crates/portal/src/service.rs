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
use std::io::Read;
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::zvariant::{Array, OwnedObjectPath, OwnedValue, Str, Value};
use zbus::{Connection, conn::Builder};

use crate::spec::{self, Method, Options};

use super::{INTERFACE, NAME, PATH};

mod session;

use session::{DisplayCache, spawn};

/// The `FileChooser` object `xdg-desktop-portal` calls.
pub struct Backend {
    /// The binary each picker is a child of.
    exe: PathBuf,
    /// The compositor socket found for this backend's environment, cached between spawns.
    display_cache: DisplayCache,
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
        let mut child = match spawn(&self.exe, &args, &self.display_cache) {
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

        // Waited for with short yields: the pause grows to a 10ms ceiling, so an idle dialog
        // checks its window a hundred times a second at most — negligible for a single
        // dialog — and the exit is seen at the next poll within 10ms.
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
            pause = (pause * 2).min(Duration::from_millis(10));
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
        let reported = report
            .as_ref()
            .and_then(|report| std::fs::read_to_string(report.path()).ok())
            .map(|text| spec::report(&text));
        // A request that asked for choices expects every one back. A report the picker never
        // wrote, or one that lost a control, would answer the frontend with a success whose
        // values are missing; that is a failure instead. A request without choices keeps its
        // old answer, where only the filter could be left out.
        let needs_choices = !request.choices.is_empty() && answer.response == spec::CHOSE;
        if needs_choices {
            match &reported {
                None => {
                    eprintln!("sheath: the picker reported no choices");
                    return (spec::FAILED, HashMap::new());
                }
                Some(report) if report.choices.len() != request.choices.len() => {
                    eprintln!(
                        "sheath: the picker reported {} of {} choices",
                        report.choices.len(),
                        request.choices.len()
                    );
                    return (spec::FAILED, HashMap::new());
                }
                // The answer names one id and one value per control the frontend offered, in
                // that order: a report naming some other control is no answer for this one.
                Some(report)
                    if report
                        .choices
                        .iter()
                        .zip(&request.choices)
                        .any(|((id, _), asked)| *id != asked.id) =>
                {
                    eprintln!("sheath: the picker reported choices the request did not name");
                    return (spec::FAILED, HashMap::new());
                }
                Some(_) => {}
            }
        }
        let report = reported.unwrap_or_default();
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
                display_cache: Mutex::new(None),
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
mod tests;
