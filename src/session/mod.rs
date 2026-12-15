//! The folder the window was left in, so the next launch opens there. Machine-owned state in the
//! state directory, ignored when it cannot be read.

mod appearance;

#[cfg(test)]
pub(crate) use appearance::appearance_seed_at;
#[cfg(target_os = "linux")]
pub(crate) use appearance::{appearance_seed, keep_appearance};

use crate::config;
use kdl::{KdlDocument, KdlEntry, KdlNode};
use rune::Appearance;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const FILE: &str = "session.kdl";

/// How long a remembered value waits for a quiet spell before it is written: a keyboard
/// grip held down repeats its key every few dozen milliseconds, and each repeat changing
/// the value would rewrite and rename the file every time, where one write after the
/// repeats stop carries the value that finally stands.
const SETTLE: Duration = Duration::from_millis(200);

#[derive(Default)]
pub struct Session {
    state: config::State,
    folder: Option<PathBuf>,
    // Kind, size and date column widths, in points.
    columns: Option<[f32; 3]>,
    // The terminal pane's height, in points, so it opens at the size it was left.
    pane: Option<f32>,
    // The sidebar's and inspector's widths, in points, and whether the sidebar shows:
    // the side panes open at the sizes and state they were left in.
    sidebar_width: Option<f32>,
    inspector_width: Option<f32>,
    sidebar_open: Option<bool>,
    // The desktop appearance the last run saw (light/dark and reduced motion), so the next
    // launch can seed Rune with it instead of waiting on the portal before the first frame.
    appearance: Option<Appearance>,
    // When a remembered value last changed and its write is still owed: `None` means the
    // file already says what the session holds. Each new change restarts the quiet spell.
    changed_at: Option<Instant>,
}

impl Session {
    pub fn load() -> Session {
        Session::open(config::State::load(FILE))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Session {
        Session::open(config::State::at(path))
    }

    fn open(state: config::State) -> Session {
        let mut session = Session {
            state,
            ..Session::default()
        };
        let Some(text) = session.state.read() else {
            return session;
        };
        match parse(&text) {
            Ok(parsed) => {
                session.folder = parsed.folder;
                session.columns = parsed.columns;
                session.pane = parsed.pane;
                session.sidebar_width = parsed.sidebar_width;
                session.inspector_width = parsed.inspector_width;
                session.sidebar_open = parsed.sidebar_open;
                session.appearance = parsed.appearance;
            }
            Err(err) => session
                .state
                .fail(&format!("{err}. The window opens in its default folder.")),
        }
        session
    }

    pub fn error(&self) -> Option<&str> {
        self.state.error()
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The saved folder when it is not the one being opened and is no longer a folder, so the
    /// caller can say why the window opened elsewhere before entering the new folder
    /// replaces it in memory. `saved_is_dir` is the caller's already-known answer when startup
    /// already statted the folder (`Some`); `None` stats it here when the answer is needed,
    /// which opening the saved folder itself never does.
    pub fn dropped_folder(&self, opened: &Path, saved_is_dir: Option<bool>) -> Option<&Path> {
        self.folder.as_deref().filter(|folder| {
            *folder != opened && !saved_is_dir.unwrap_or_else(|| crate::vfs::is_dir(folder))
        })
    }

    pub fn columns(&self) -> Option<[f32; 3]> {
        self.columns
    }

    pub fn pane(&self) -> Option<f32> {
        self.pane
    }

    pub fn sidebar_width(&self) -> Option<f32> {
        self.sidebar_width
    }

    pub fn inspector_width(&self) -> Option<f32> {
        self.inspector_width
    }

    pub fn sidebar_open(&self) -> Option<bool> {
        self.sidebar_open
    }

    /// Remembers the terminal pane's height after a drag, not on every frame of one. The
    /// write is owed rather than made: it lands once the changes settle, on [`flush`] at
    /// a navigation or close, or on the settled write a frame makes.
    pub fn remember_pane(&mut self, height: f32) {
        if self.pane == Some(height) {
            return;
        }
        self.pane = Some(height);
        self.mark_changed();
    }

    /// Remembers a folder, owed rather than written at once, like the pane and column
    /// widths above: entering a folder used to rewrite and rename the session file
    /// before the listing reloaded -- on startup and on every navigation alike -- where
    /// the settled write a frame makes (or the flush a close makes) now carries the
    /// folder that finally stands, and any pane or width value a resize left owed
    /// along with it. Remembering the folder already held marks nothing new, so a
    /// repeat entry neither rewrites the file nor restarts the quiet spell.
    pub fn remember(&mut self, folder: &Path) {
        if self.folder.as_deref() != Some(folder) {
            self.folder = Some(folder.to_path_buf());
            self.mark_changed();
        }
    }

    /// Remembers the column widths after a resize, not on every frame of one. Like
    /// [`remember_pane`](Session::remember_pane), the write is owed until the changes
    /// settle, a navigation or a close.
    pub fn remember_columns(&mut self, columns: [f32; 3]) {
        if self.columns == Some(columns) {
            return;
        }
        self.columns = Some(columns);
        self.mark_changed();
    }

    /// Remembers the side panes' widths and whether the sidebar shows, once a resize or
    /// toggle has settled, not on every frame of one.
    pub fn remember_panes(&mut self, sidebar_width: f32, inspector_width: f32, sidebar_open: bool) {
        let panes = (
            Some(sidebar_width),
            Some(inspector_width),
            Some(sidebar_open),
        );
        if (self.sidebar_width, self.inspector_width, self.sidebar_open) == panes {
            return;
        }
        self.sidebar_width = Some(sidebar_width);
        self.inspector_width = Some(inspector_width);
        self.sidebar_open = Some(sidebar_open);
        self.mark_changed();
    }

    fn mark_changed(&mut self) {
        self.changed_at = Some(Instant::now());
    }

    /// Writes the session when a remembered value is still owed to the file, and says
    /// whether it wrote: a navigation that changes nothing writes nothing, as it did
    /// before the writes were debounced.
    pub fn flush(&mut self) -> bool {
        self.adopt_pending();
        if self.changed_at.is_none() {
            return false;
        }
        self.changed_at = None;
        self.save();
        true
    }

    /// Writes the owed value once the changes have been quiet for [`SETTLE`], and says
    /// whether it wrote.
    pub fn flush_settled(&mut self) -> bool {
        self.adopt_pending();
        if self.changed_at.is_some_and(|at| at.elapsed() >= SETTLE) {
            self.flush()
        } else {
            false
        }
    }

    /// How long until the owed value settles, or `None` when the file is current, so a
    /// caller with a wake-up to schedule can ask for one at the settling moment instead
    /// of leaving the write to whatever wakes the window next.
    pub fn settle_wait(&self) -> Option<Duration> {
        self.changed_at
            .map(|at| SETTLE.saturating_sub(at.elapsed()))
    }

    fn save(&mut self) {
        self.state.write(&render(
            self.folder.as_deref(),
            self.columns,
            self.pane,
            self.sidebar_width,
            self.inspector_width,
            self.sidebar_open,
            self.appearance,
        ));
    }
}

fn render(
    folder: Option<&Path>,
    columns: Option<[f32; 3]>,
    pane: Option<f32>,
    sidebar_width: Option<f32>,
    inspector_width: Option<f32>,
    sidebar_open: Option<bool>,
    appearance: Option<Appearance>,
) -> String {
    let mut doc = KdlDocument::new();
    if let Some(folder) = folder {
        let mut node = KdlNode::new("folder");
        node.push(KdlEntry::new(folder.to_string_lossy().into_owned()));
        doc.nodes_mut().push(node);
    }
    if let Some([kind, size, date]) = columns {
        let mut node = KdlNode::new("columns");
        node.push(KdlEntry::new_prop("kind", kind as f64));
        node.push(KdlEntry::new_prop("size", size as f64));
        node.push(KdlEntry::new_prop("date", date as f64));
        doc.nodes_mut().push(node);
    }
    if let Some(height) = pane {
        let mut node = KdlNode::new("pane");
        node.push(KdlEntry::new(height as f64));
        doc.nodes_mut().push(node);
    }
    if let Some(width) = sidebar_width {
        let mut node = KdlNode::new("sidebar-width");
        node.push(KdlEntry::new(width as f64));
        doc.nodes_mut().push(node);
    }
    if let Some(width) = inspector_width {
        let mut node = KdlNode::new("inspector-width");
        node.push(KdlEntry::new(width as f64));
        doc.nodes_mut().push(node);
    }
    if let Some(open) = sidebar_open {
        let mut node = KdlNode::new("sidebar-open");
        node.push(KdlEntry::new(open));
        doc.nodes_mut().push(node);
    }
    if let Some(appearance) = appearance {
        doc.nodes_mut().push(appearance::node(appearance));
    }
    doc.autoformat();
    format!("// What the window was last showing. Sheath owns this file.\n{doc}")
}

struct Parsed {
    folder: Option<PathBuf>,
    columns: Option<[f32; 3]>,
    pane: Option<f32>,
    sidebar_width: Option<f32>,
    inspector_width: Option<f32>,
    sidebar_open: Option<bool>,
    appearance: Option<Appearance>,
}

fn parse(text: &str) -> Result<Parsed, String> {
    let doc: KdlDocument = text.parse().map_err(|err: kdl::KdlError| err.to_string())?;
    // The first node of each kind that is typed as the kind expects: a duplicate written
    // over the good one with the wrong type (`folder 123` above `folder "/tmp"`) skips to
    // the valid entry instead of reading as unset.
    let number = |name: &str| {
        doc.nodes()
            .iter()
            .filter(|node| node.name().value() == name)
            .find_map(|node| {
                node.get(0)
                    .and_then(|entry| entry.as_float())
                    .map(|value| value as f32)
            })
    };
    let folder = doc
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "folder")
        .find_map(|node| node.get(0).and_then(|entry| entry.as_string()))
        .map(PathBuf::from);
    let columns = doc
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "columns")
        .find_map(|node| {
            let read = |name: &str| node.get(name).and_then(|entry| entry.as_float());
            Some([
                read("kind")? as f32,
                read("size")? as f32,
                read("date")? as f32,
            ])
        });
    let sidebar_open = doc
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "sidebar-open")
        .find_map(|node| node.get(0).and_then(|entry| entry.as_bool()));
    Ok(Parsed {
        folder,
        columns,
        pane: number("pane"),
        sidebar_width: number("sidebar-width"),
        inspector_width: number("inspector-width"),
        sidebar_open,
        appearance: appearance::appearance_in_doc(&doc),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_survives_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());
        assert_eq!(session.folder(), None, "a missing file remembers nothing");

        session.remember(dir.path());
        assert_eq!(
            Session::at(path.clone()).folder(),
            None,
            "remembering alone writes nothing yet"
        );
        session.flush();
        assert_eq!(Session::at(path).folder(), Some(dir.path()));
    }

    #[test]
    fn the_column_widths_survive_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());

        session.remember_columns([150.0, 92.0, 158.0]);
        session.remember(dir.path());
        session.flush();

        let loaded = Session::at(path);
        assert_eq!(loaded.columns(), Some([150.0, 92.0, 158.0]));
        assert_eq!(loaded.folder(), Some(dir.path()));
    }

    #[test]
    fn the_pane_widths_survive_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());

        session.remember_panes(240.0, 300.0, false);
        // A later flush of anything else carries the panes along, not over them.
        session.remember(dir.path());
        session.flush();

        let loaded = Session::at(path);
        assert_eq!(loaded.sidebar_width(), Some(240.0));
        assert_eq!(loaded.inspector_width(), Some(300.0));
        assert_eq!(loaded.sidebar_open(), Some(false));
        assert_eq!(loaded.folder(), Some(dir.path()));
    }

    #[test]
    fn a_debounced_value_is_written_on_flush_not_on_the_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());

        session.remember_columns([150.0, 92.0, 158.0]);
        assert_eq!(
            Session::at(path.clone()).columns(),
            None,
            "the change alone writes nothing yet"
        );
        assert!(!session.flush_settled(), "nothing has settled yet");

        assert!(session.flush(), "the owed write lands on flush");
        assert_eq!(
            Session::at(path.clone()).columns(),
            Some([150.0, 92.0, 158.0])
        );
        assert!(!session.flush(), "a second flush writes nothing again");
    }

    #[test]
    fn a_session_file_without_pane_widths_reads_them_as_unset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            format!(
                "folder \"{}\"\ncolumns kind=150.0 size=92.0 date=158.0\npane 200.0\n",
                dir.path().display()
            ),
        )
        .unwrap();

        let loaded = Session::at(path);
        assert_eq!(loaded.folder(), Some(dir.path()));
        assert_eq!(loaded.columns(), Some([150.0, 92.0, 158.0]));
        assert_eq!(loaded.pane(), Some(200.0));
        assert_eq!(
            loaded.sidebar_width(),
            None,
            "no widths saved, no widths read"
        );
        assert_eq!(loaded.inspector_width(), None);
        assert_eq!(loaded.sidebar_open(), None);
    }

    #[test]
    fn a_wrong_typed_duplicate_skips_to_the_valid_folder_and_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            format!(
                "folder 123\nfolder \"{}\"\n\
                 columns kind=\"wide\" size=92.0 date=158.0\n\
                 columns kind=150.0 size=92.0 date=158.0\n\
                 pane \"tall\"\npane 200.0\n\
                 sidebar-width \"wide\"\nsidebar-width 300.0\n\
                 inspector-width #true\ninspector-width 240.0\n\
                 sidebar-open \"yes\"\nsidebar-open #true\n",
                dir.path().display()
            ),
        )
        .unwrap();

        let loaded = Session::at(path);
        assert_eq!(
            loaded.folder(),
            Some(dir.path()),
            "the numeric folder is passed over for the valid one"
        );
        assert_eq!(loaded.columns(), Some([150.0, 92.0, 158.0]));
        assert_eq!(loaded.pane(), Some(200.0));
        assert_eq!(loaded.sidebar_width(), Some(300.0));
        assert_eq!(loaded.inspector_width(), Some(240.0));
        assert_eq!(loaded.sidebar_open(), Some(true));
    }

    #[test]
    fn a_damaged_file_remembers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, "folder {").unwrap();
        let session = Session::at(path.clone());
        assert_eq!(session.folder(), None);
        let error = session.error().expect("the damage is reported, not silent");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(
            error.contains("default folder"),
            "and says where the window opens instead: {error}"
        );
    }

    #[test]
    fn a_saved_folder_that_is_gone_is_the_dropped_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let gone = dir.path().join("gone");
        let mut session = Session::at(path.clone());
        session.remember(&gone);
        session.flush();

        let loaded = Session::at(path);
        assert_eq!(loaded.folder(), Some(gone.as_path()));
        assert_eq!(
            loaded.dropped_folder(dir.path(), None),
            Some(gone.as_path()),
            "the folder opened instead is not the saved one, and the saved one is gone"
        );
        assert_eq!(
            loaded.dropped_folder(dir.path(), Some(false)),
            Some(gone.as_path()),
            "a known-gone saved folder is the dropped one without re-statting it"
        );
        assert_eq!(
            loaded.dropped_folder(dir.path(), Some(true)),
            None,
            "a saved folder startup already found standing is not dropped"
        );
        assert_eq!(
            loaded.dropped_folder(&gone, None),
            None,
            "opening the saved folder itself drops nothing"
        );
        assert_eq!(
            Session::at(dir.path().join("other.kdl")).dropped_folder(dir.path(), None),
            None,
            "a session that saved no folder drops none"
        );
    }

    /// Perf bench (print-only): the wall time 500 distinct-value `remember_columns`
    /// calls take — a held keyboard grip's repeats, each changing the value so the
    /// same-value guard cannot fire. Before the debounce every call rendered and
    /// rewrote the file; after it, the calls only record, and the flush after the
    /// loop (untimed) lands the last value on both. Run with:
    /// `cargo test --release perf_session_repeat -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "perf bench: cargo test --release perf_session_repeat -- --ignored --nocapture --test-threads=1"]
    fn perf_session_repeat() {
        use std::time::Instant;

        const CALLS: usize = 500;
        const SAMPLES: usize = 9;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut session = Session::at(path.clone());
        let mut last = [0.0f32; 3];
        let mut run = |s: &mut Session, base: f32| {
            for i in 0..CALLS {
                last = [base + i as f32, 92.0, 158.0];
                s.remember_columns(last);
            }
        };
        run(&mut session, 0.0);
        let mut samples = Vec::with_capacity(SAMPLES);
        for sample in 0..SAMPLES {
            let at = Instant::now();
            run(&mut session, (sample + 1) as f32 * 10_000.0);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[SAMPLES / 2];
        session.remember(dir.path());
        session.flush();
        assert_eq!(
            Session::at(path).columns(),
            Some(last),
            "the last value lands once the session is flushed"
        );
        eprintln!(
            "perf_session_repeat median_ms={median:.3} per_call_ns={:.0} \
             calls={CALLS} samples={SAMPLES}",
            median * 1e6 / CALLS as f64
        );
    }
}
