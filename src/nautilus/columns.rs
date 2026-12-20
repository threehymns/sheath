use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Latest, Waker};

use super::host::Host;
use super::menu::PRELOAD_DELAY;
use super::model::Column;
use super::paths::supported;

/// How long a failed columns or attributes request waits before asking a fresh host again.
const REQUEST_RETRY: Duration = Duration::from_secs(1);

/// The columns the extensions offer, loaded once with the rest of a session.
pub struct Columns {
    host: Arc<Host>,
    columns: Vec<Column>,
    loaded: bool,
    generation: u64,
    retry_at: Option<Instant>,
    jobs: Latest<ColumnsAnswer>,
}

struct ColumnsAnswer {
    generation: u64,
    result: Result<Vec<Column>, String>,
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
            generation: 0,
            retry_at: None,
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
        if !supported() {
            return;
        }
        let generation = self.host.generation();
        if self.generation != generation {
            self.jobs.cancel();
            self.columns.clear();
            self.loaded = false;
            self.retry_at = None;
            self.generation = generation;
        }
        if self.loaded || self.retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.retry_at = None;
        let host = self.host.clone();
        self.jobs.request_if_changed(&(), move |()| ColumnsAnswer {
            generation,
            result: host.columns_at(generation),
        });
    }

    /// How long until a failed request may be retried, when one is waiting.
    pub fn retry_in(&self) -> Option<Duration> {
        self.retry_at
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        if answer.generation != self.host.generation() {
            // The host was replaced while this answer was on its way; do not show columns
            // from the old host.
            self.jobs.cancel();
            self.columns.clear();
            self.loaded = false;
            self.generation = self.host.generation();
            return match answer.result {
                Ok(_) => {
                    self.retry_at = None;
                    None
                }
                Err(err) => {
                    self.retry_at = Some(Instant::now() + REQUEST_RETRY);
                    Some(Err(err))
                }
            };
        }
        match answer.result {
            Ok(columns) => {
                self.columns = columns;
                self.loaded = true;
                self.retry_at = None;
                Some(Ok(()))
            }
            Err(err) => {
                self.jobs.cancel();
                self.columns.clear();
                self.retry_at = Some(Instant::now() + REQUEST_RETRY);
                Some(Err(err))
            }
        }
    }

    pub fn stop(&mut self) {
        if !self.loaded
            && self.columns.is_empty()
            && self.retry_at.is_none()
            && !self.jobs.is_pending()
        {
            return;
        }
        self.jobs.cancel();
        self.columns.clear();
        self.loaded = false;
        self.retry_at = None;
    }
}

/// What `Attributes` was asked for: the columns' attributes, the rows that need them, and the
/// listing revision they came from so a reload at the same paths asks again.
#[derive(Clone, PartialEq, Eq)]
struct AttributeAsk {
    attributes: Vec<String>,
    paths: Vec<PathBuf>,
    listing: u64,
}

struct AttributeAnswer {
    generation: u64,
    result: Result<HashMap<PathBuf, HashMap<String, String>>, String>,
}

/// The attribute values the extension columns need, for the rows in the view.
///
/// InfoProviders fill these per file, so the list asks for a whole view at once rather than a
/// process per row. Without extension columns nothing is asked for.
pub struct Attributes {
    host: Arc<Host>,
    values: HashMap<PathBuf, HashMap<String, String>>,
    generation: u64,
    retry_at: Option<Instant>,
    asked: Option<(Vec<String>, u64)>,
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
            generation: 0,
            retry_at: None,
            asked: None,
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

    /// Whether this request differs from the one already asked for, so the list can skip
    /// collecting every row's path while the same columns and listing are covered.
    pub fn wants(&self, attributes: &[String], listing: u64) -> bool {
        if !supported() || attributes.is_empty() {
            return false;
        }
        if self.generation != self.host.generation() {
            return true;
        }
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        if self.retry_at.is_some() {
            return true;
        }
        self.asked
            .as_ref()
            .is_none_or(|(asked, asked_listing)| *asked_listing != listing || asked != attributes)
    }

    pub fn preload(&mut self, attributes: &[String], paths: &[PathBuf], listing: u64) {
        if !supported() || attributes.is_empty() || paths.is_empty() {
            self.stop();
            return;
        }
        let generation = self.host.generation();
        if self.generation != generation {
            self.jobs.cancel();
            self.values.clear();
            self.retry_at = None;
            self.asked = None;
            self.generation = generation;
        }
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.retry_at = None;
        let ask = AttributeAsk {
            attributes: attributes.to_vec(),
            paths: paths.to_vec(),
            listing,
        };
        self.asked = Some((attributes.to_vec(), listing));
        let host = self.host.clone();
        self.jobs
            .request_if_changed(&ask, move |ask| AttributeAnswer {
                generation,
                result: host.attributes_at(&ask.attributes, &ask.paths, generation),
            });
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        if answer.generation != self.host.generation() {
            // The host was replaced while this answer was on its way; do not cache attributes
            // from the old host.
            self.jobs.cancel();
            self.asked = None;
            self.values.clear();
            self.generation = self.host.generation();
            return match answer.result {
                Ok(_) => {
                    self.retry_at = None;
                    None
                }
                Err(err) => {
                    self.retry_at = Some(Instant::now() + REQUEST_RETRY);
                    Some(Err(err))
                }
            };
        }
        match answer.result {
            Ok(values) => {
                self.values = values;
                self.retry_at = None;
                Some(Ok(()))
            }
            Err(err) => {
                self.jobs.cancel();
                self.asked = None;
                self.values.clear();
                self.retry_at = Some(Instant::now() + REQUEST_RETRY);
                Some(Err(err))
            }
        }
    }

    /// How long until a failed request may be retried, when one is waiting.
    pub fn retry_in(&self) -> Option<Duration> {
        self.retry_at
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    pub fn stop(&mut self) {
        self.jobs.cancel();
        self.values.clear();
        self.retry_at = None;
        self.asked = None;
    }
}

/// How wide one extension column is drawn; they are static, so a folder's rows line up without
/// a per-folder width that the user would have to resize again elsewhere.
pub const COLUMN_WIDTH: f32 = 140.0;
