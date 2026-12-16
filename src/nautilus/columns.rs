use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{Latest, Waker};

use super::host::Host;
use super::menu::PRELOAD_DELAY;
use super::model::Column;
use super::paths::supported;

/// The columns the extensions offer, loaded once with the rest of a session.
pub struct Columns {
    host: Arc<Host>,
    columns: Vec<Column>,
    loaded: bool,
    jobs: Latest<Result<Vec<Column>, String>>,
}

impl Default for Columns {
    fn default() -> Columns {
        Columns::with(Host::shared())
    }
}

impl Columns {
    pub fn with(host: Arc<Host>) -> Columns {
        Columns {
            host,
            columns: Vec::new(),
            loaded: false,
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

    pub fn set_waker(&self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Asks the host once for every column the installed extensions add.
    pub fn preload(&mut self) {
        if !supported() || self.loaded {
            return;
        }
        let host = self.host.clone();
        self.jobs.request_if_changed(&(), move |()| host.columns());
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let result = self.jobs.take()?;
        self.loaded = true;
        match result {
            Ok(columns) => {
                self.columns = columns;
                Some(Ok(()))
            }
            Err(err) => {
                self.columns.clear();
                Some(Err(err))
            }
        }
    }

    pub fn stop(&mut self) {
        if !self.loaded && self.columns.is_empty() && !self.jobs.is_pending() {
            return;
        }
        self.jobs.cancel();
        self.columns.clear();
        self.loaded = false;
    }
}

/// What `Attributes` was asked for: the columns' attributes and the rows that need them.
#[derive(Clone, PartialEq, Eq)]
struct AttributeAsk {
    attributes: Vec<String>,
    paths: Vec<PathBuf>,
}

struct AttributeAnswer {
    result: Result<HashMap<PathBuf, HashMap<String, String>>, String>,
}

/// The attribute values the extension columns need, for the rows in the view.
///
/// InfoProviders fill these per file, so the list asks for a whole view at once rather than a
/// process per row. Without extension columns nothing is asked for.
pub struct Attributes {
    host: Arc<Host>,
    values: HashMap<PathBuf, HashMap<String, String>>,
    jobs: Latest<AttributeAnswer>,
}

impl Default for Attributes {
    fn default() -> Attributes {
        Attributes::with(Host::shared())
    }
}

impl Attributes {
    pub fn with(host: Arc<Host>) -> Attributes {
        Attributes {
            host,
            values: HashMap::new(),
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

    pub fn set_waker(&self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    /// One attribute of one row, or nothing when the extension did not set it.
    pub fn get(&self, path: &Path, attribute: &str) -> &str {
        self.values
            .get(path)
            .and_then(|attributes| attributes.get(attribute))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn preload(&mut self, attributes: &[String], paths: &[PathBuf]) {
        if !supported() || attributes.is_empty() || paths.is_empty() {
            self.stop();
            return;
        }
        let ask = AttributeAsk {
            attributes: attributes.to_vec(),
            paths: paths.to_vec(),
        };
        let host = self.host.clone();
        self.jobs
            .request_if_changed(&ask, move |ask| AttributeAnswer {
                result: host.attributes(&ask.attributes, &ask.paths),
            });
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        match answer.result {
            Ok(values) => {
                self.values = values;
                Some(Ok(()))
            }
            Err(err) => {
                self.values.clear();
                Some(Err(err))
            }
        }
    }

    pub fn stop(&mut self) {
        if self.values.is_empty() && !self.jobs.is_pending() {
            return;
        }
        self.jobs.cancel();
        self.values.clear();
    }
}

/// How wide one extension column is drawn; they are static, so a folder's rows line up without
/// a per-folder width that the user would have to resize again elsewhere.
pub const COLUMN_WIDTH: f32 = 140.0;
