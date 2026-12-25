use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_process::Child;
use futures_lite::StreamExt;
use futures_lite::future;
use futures_lite::io::AsyncReadExt;
use zbus::fdo::{DBusProxy, RequestNameFlags};
use zbus::zvariant::{Array, OwnedObjectPath, OwnedValue, Str, Structure, Value};
use zbus::{Connection, conn::Builder};

use crate::spec::{self, Method, Options};

use super::{INTERFACE, NAME, PATH};

mod session;

use session::{DisplayCache, spawn};

pub struct Backend {
    exe: PathBuf,
    display_cache: DisplayCache,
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
        if method == Method::SaveFiles
            && let Err(error) = spec::validate_names(&request.names)
        {
            eprintln!("sheath: {error}");
            return (spec::FAILED, HashMap::new());
        }
        let wants_report = (method != Method::SaveFiles && !request.filters.is_empty())
            || !request.choices.is_empty();
        let report = if wants_report {
            match tempfile::Builder::new().prefix("sheath-report-").tempfile() {
                Ok(report) => Some(report),
                Err(error) => {
                    eprintln!("sheath: couldn’t make the report file: {error}");
                    return (spec::FAILED, HashMap::new());
                }
            }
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
        let mut stdout = child.stdout.take().expect("the picker’s stdout is piped");
        let stderr = child.stderr.take();
        // Both pipes are drained while the picker runs: a long set of paths fills the output pipe
        // before the child exits, and the child would then wait for a reader that is itself
        // waiting for the child. The stderr read is kept for a picker that dies without a word.
        let output = async move {
            let mut buffer = Vec::new();
            let result = stdout.read_to_end(&mut buffer).await;
            (buffer, result)
        };
        let complaints = async move {
            let mut buffer = Vec::new();
            let result = match stderr {
                Some(mut stderr) => stderr.read_to_end(&mut buffer).await,
                None => Ok(0),
            };
            (buffer, result)
        };
        let control = Arc::new(RequestControl::new(child));
        let object = RequestObject {
            control: control.clone(),
        };
        match self
            .connection
            .object_server()
            .at(handle.clone(), object)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                eprintln!("sheath: the request at {handle} is already exported");
                control.close();
                let _ = control.wait_for_exit().await;
                return (spec::FAILED, HashMap::new());
            }
            Err(error) => {
                eprintln!("sheath: couldn’t export the request at {handle}: {error}");
                control.close();
                let _ = control.wait_for_exit().await;
                return (spec::FAILED, HashMap::new());
            }
        }

        let (status, ((output, output_read), (complaints, complaints_read))) =
            future::zip(control.wait_for_exit(), future::zip(output, complaints)).await;
        let cancelled = control.is_closed();

        let _ = self
            .connection
            .object_server()
            .remove::<RequestObject, _>(handle)
            .await;
        if cancelled {
            return (spec::CANCELLED, HashMap::new());
        }
        if let Err(error) = complaints_read {
            eprintln!("sheath: couldn’t read the picker’s errors: {error}");
        }
        if let Err(error) = output_read {
            eprintln!("sheath: couldn’t read the picker’s answer: {error}");
            return (spec::FAILED, HashMap::new());
        }
        let answer = spec::outcome(status, &output);
        if answer.response == spec::FAILED {
            eprintln!("sheath: the picker exited with {status:?}");
        }
        if !complaints.is_empty() {
            eprintln!(
                "sheath: picker: {}",
                String::from_utf8_lossy(&complaints).trim_end()
            );
        }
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
            report
                .filter
                .and_then(|index| frontend_filter(options, index))
        };
        let choices = if answer.response == spec::CHOSE {
            report.choices
        } else {
            Vec::new()
        };
        (answer.response, results(&paths, current_filter, &choices))
    }
}

struct RequestControl {
    child: Mutex<Option<Child>>,
    closed: AtomicBool,
}

impl RequestControl {
    fn new(child: Child) -> Self {
        Self {
            child: Mutex::new(Some(child)),
            closed: AtomicBool::new(false),
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(child) = self
            .child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            let _ = child.kill();
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    async fn wait_for_exit(&self) -> Option<i32> {
        let status = {
            let mut child = self
                .child
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match child.as_mut() {
                Some(child) => child.status(),
                None => return None,
            }
        };
        let code = status.await.ok().and_then(|status| status.code());
        self.child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        code
    }
}

struct RequestObject {
    control: Arc<RequestControl>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl RequestObject {
    fn close(&self) {
        self.control.close();
    }
}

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
    results.insert(
        "uris".to_owned(),
        OwnedValue::try_from(Value::Array(Array::from(uris)))
            .expect("an array of strings is an owned value"),
    );
    if let Some(filter) = current_filter {
        results.insert("current_filter".to_owned(), filter);
    }
    // The protocol's answer is `a(ss)`: one id and one selected value per choice the request
    // offered, in the order it offered them.
    if !choices.is_empty() {
        results.insert(
            "choices".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(choices.to_vec())))
                .expect("an array of string pairs is an owned value"),
        );
    }
    results
}

fn offered_filters(options: &HashMap<String, OwnedValue>) -> Vec<(String, Vec<(u32, String)>)> {
    let filters = options
        .get("filters")
        .and_then(|value| Vec::<(String, Vec<(u32, String)>)>::try_from(value.clone()).ok())
        .unwrap_or_default();
    if !filters.is_empty() {
        return filters;
    }
    options
        .get("current_filter")
        .and_then(|value| <(String, Vec<(u32, String)>)>::try_from(value.clone()).ok())
        .into_iter()
        .collect()
}

fn frontend_filter(options: &HashMap<String, OwnedValue>, index: usize) -> Option<OwnedValue> {
    let filter = offered_filters(options).into_iter().nth(index)?;
    OwnedValue::try_from(Value::Structure(Structure::from(filter))).ok()
}

fn path_option(options: &HashMap<String, OwnedValue>, key: &str) -> Option<PathBuf> {
    options.get(key).and_then(|value| {
        if let Ok(bytes) = Vec::<u8>::try_from(value.clone()) {
            let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
            return (!bytes.is_empty()).then(|| spec::path_from_bytes(bytes));
        }
        String::try_from(value.clone()).ok().map(PathBuf::from)
    })
}

fn read_options(options: &HashMap<String, OwnedValue>) -> Options {
    Options {
        directory: flag(options.get("directory")),
        multiple: flag(options.get("multiple")),
        non_modal: options
            .get("modal")
            .and_then(|value| bool::try_from(value.clone()).ok())
            == Some(false),
        name: options
            .get("current_name")
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap_or_default(),
        // `current_file` is an `ay` like `current_folder`: a NUL-terminated path, not a URI.
        current_file: path_option(options, "current_file"),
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
        current_folder: path_option(options, "current_folder"),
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

pub fn serve() -> Result<(), String> {
    async_io::block_on(serve_backend())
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
    serve_on(connection, exe).await
}

async fn serve_on(connection: Connection, exe: PathBuf) -> Result<(), String> {
    connection
        .object_server()
        .at(
            PATH,
            Backend {
                exe,
                display_cache: DisplayCache::default(),
                connection: connection.clone(),
            },
        )
        .await
        .map_err(|error| format!("couldn’t serve {INTERFACE}: {error}"))?;
    let dbus = DBusProxy::new(&connection)
        .await
        .map_err(|error| format!("couldn’t reach the bus daemon: {error}"))?;
    let mut lost = dbus
        .receive_name_lost_with_args(&[(0, NAME)])
        .await
        .map_err(|error| format!("couldn’t watch {NAME}: {error}"))?;
    connection
        .request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())
        .await
        .map_err(|error| format!("couldn’t own {NAME}: {error}"))?;
    future::or(connection.closed(), async {
        lost.next().await;
    })
    .await;
    Ok(())
}

#[cfg(test)]
mod tests;
