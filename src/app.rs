#[cfg(not(target_arch = "wasm32"))]
mod archive;
mod browse;
mod commands;
mod drag;
mod drives;
mod drop;
mod entry;
mod files;
mod find;
mod grid;
mod input;
pub(crate) mod listing;
mod location;
mod marquee;
pub(crate) mod paths;
pub mod pick;
mod places;
pub(crate) mod preview;
mod reading;
mod rules_view;
mod scan;
mod scrolling;
mod selection;
mod sheets;
mod size;
mod sort;
mod terminal;
mod thumbs;
mod watch;

#[cfg(test)]
pub(crate) use files::{folded_name, into_itself_canon, same_folder_canon, without_descendants};
#[cfg(test)]
pub(crate) use scrolling::gone_target;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) use watch::{changed, gone_event};

pub use actions_ui::Palette;
pub use commands::SettingsTab;
pub use drag::{FileDrag, Transfer, list_drag};
pub use drop::{DriveAt, PlaceAt};
pub(crate) use entry::PREVIEW_LIMIT;
pub use entry::{Entry, Preview};
pub use files::Clipboard;
pub use grid::{
    GRID_PAD, GRID_ROW_HEIGHT, GRID_TOP_MARGIN, Layout, TILE_GAP, TILE_HEIGHT, TILE_WIDTH,
};
pub use input::{list_key, on_key, viewport_key};
pub use location::Location;
pub use marquee::Marquee;
pub use paths::{home_dir, is_home_path, root_dir};
pub use places::{DriveMenu, PlaceMenu, PlaceRename, place_rename_edit};
pub use rules_view::{RULE_ROW_HEIGHT, RuleDrag, RuleEdit, RuleMenu, RuleProp, rule_key};
pub use scrolling::{FILES, poll};
pub use sheets::{Sheet, SheetKind};

use rune::time::Instant;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rune::{Latest, PointerPress, TextEdit, Tx, Waker};
use rune_kit::shell::Reorder;
use rune_kit::{PaneState, SortDir, ToastEvent, ToastPage, ToastStackState};

use crate::config::{self, Store};
use crate::drives::Drives;
use crate::keybinds::{Action, Keybinds};
use crate::notice::{Notice, Notices};
use crate::places::{Places, Section};
use crate::rules::{Resolved, Rules, SortKey};
use crate::session::Session;
use crate::settings::Settings;
use crate::stall::Stalls;
use crate::system_icons::SystemIcons;
use crate::views::Views;
use actions::Recorder;

pub(crate) use listing::Listing;
use paths::{default_location, start_location};
#[cfg(test)]
pub(crate) use scan::Found;
use scan::Scan;
use watch::Watch;

pub const ROW_HEIGHT: f32 = 30.0;

pub const PLACE_ROW_GAP: f32 = 2.0;
/// Points inside a sidebar place row's top or bottom edge where a drag inserts a place
/// instead of landing in the row's folder — the one band both the drop feedback and the
/// drop itself read.
pub const PLACE_EDGE_BAND: f32 = 6.0;

pub const PLACE_ROW_HEIGHT: f32 = rune_kit::shell::ROW_HEIGHT;

/// The paths one own drag-out exported, each with the file identity it had at the start.
pub(super) type DragExport = Vec<(PathBuf, Option<(u64, u64)>)>;

pub struct App {
    pub cwd: PathBuf,
    // The open archive, when the rows come from one instead of a folder. Only the desktop build
    // has an archive reader.
    #[cfg(not(target_arch = "wasm32"))]
    archive: Option<archive::Archive>,
    pub(crate) listing: Listing,
    // The id whose preview is loaded, so a selection change that keeps it pays nothing.
    previewed: Option<String>,
    pub sort: (String, SortDir),
    pub layout: Layout,
    pub layout_cut: bool,
    pub marquee: Option<Marquee>,
    pub file_drag: Option<FileDrag>,
    // The last stale-index resolution `drop_row` scanned for: the listing version and aimed
    // path it ran under, and the row it found. Every visible row asks per commit, so an
    // unmemoized scan at 20k rows walked the listing once per row.
    drop_row_cache: std::cell::RefCell<Option<(u64, PathBuf, Option<usize>)>>,
    pub clipboard: Option<Clipboard>,
    pub typeahead: String,
    typeahead_at: Option<Instant>,
    pub preview: Option<Preview>,
    pub preview_image: Option<rune::Image>,
    // Why the preview is not a picture, when this app's decoder could not read it.
    pub preview_error: Option<String>,
    previews: preview::Previewer,
    // The rows' pictures, decoded at thumbnail size and kept per file.
    thumbs: thumbs::Thumbs,
    // The desktop icon theme, read the first time a row asks for a picture from it.
    system_icons: SystemIcons,
    // Only a folder on demand: walking a tree costs too much to do for every row. The walk runs
    // on a worker, so the frame that asks for it never waits.
    pub folder_size: Option<(u64, usize)>,
    sizer: size::Sizer,
    // Reads the selected row: a folder's entry count or a file's text. On a worker, because a
    // sleeping drive does not answer a read on the frame.
    reads: reading::Reader,
    // The recursive search below the folder on screen, and the index behind it.
    finder: find::Finder,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    pub search: TextEdit,
    pub show_hidden: bool,
    pub history: Vec<Location>,
    pub at: usize,
    pub error: Option<String>,
    // An error a paste or drop reported, held across the reload it starts: the scan landing
    // would otherwise clear it with the folder reading fine, and the refusal flash unseen.
    // Tagged with the folder it belongs to, so a stale scan for another folder landing first
    // neither applies nor discards it.
    deferred_error: Option<(PathBuf, String)>,
    pub sheet: Option<Sheet>,
    pub menu: Option<PointerPress>,
    pub menu_rules: bool,
    // The menu for a right click that found no row, over the empty space of the list.
    pub empty_menu: Option<PointerPress>,
    // The menu for a right click on the header, to keep or drop a column.
    pub header_menu: Option<PointerPress>,
    pub place_menu: Option<PlaceMenu>,
    pub drive_menu: Option<DriveMenu>,
    pub place_rename: Option<PlaceRename>,
    pub settings: Option<SettingsTab>,
    pub palette: Option<Palette>,
    pub config: Settings,
    pub rules: Rules,
    pub rule_error: Option<String>,
    pub rule_drag: RuleDrag,
    pub rule_picker: Option<usize>,
    pub rule_reveal: Option<(String, u8)>,
    pub rule_query: Option<String>,
    pub rule_edit: Option<RuleEdit>,
    pub rule_delete_ask: Option<usize>,
    pub rule_dragged: bool,
    pub visit: Resolved,
    pub views: Views,
    pub places: Places,
    pub drives: Drives,
    pub favourites_drag: Reorder,
    pub locations_drag: Reorder,
    pub notices: Notices,
    /// Whether the pointer rests on the toast stack, so a toast closed under it can keep the
    /// survivor's time paused until the pointer really leaves.
    notice_over: bool,
    /// Where the pointer last was in the window, so a stack that has just come back under it
    /// knows the pointer never left: Rune sends no new hover change for an element that mounts
    /// under a still pointer.
    pointer_at: Option<(f32, f32)>,
    /// The rect the toast stack last laid out in. Kept while the stack is empty, because that
    /// is where the next toast mounts.
    notice_at: [f32; 4],
    /// The monotonic clock the toast stack times by, started with the app.
    started: Instant,
    pub keybinds: Keybinds,
    /// The entries the settings codec skipped in the config file as last read, joined as
    /// one message, and the store generation they were read from: `reload_rules`
    /// re-reads them only when the store has moved on, so a startup or an
    /// `apply_config` that just read the files does not walk them twice.
    config_problem: Option<String>,
    config_problem_generation: u64,
    /// The keybinds codec's skipped entries, captured the same way as the config's.
    keybinds_problem: Option<String>,
    keybinds_problem_generation: u64,
    /// The bottom terminal pane and the shell behind it.
    pub term: rune_tty::Terminal,
    /// The appearance the last frame drew in, so a shell started from a poll gets the same
    /// colours the pane paints with.
    pub dark: std::cell::Cell<bool>,
    /// The device scale: a terminal's cell is a whole number of its pixels.
    pub scale: std::cell::Cell<f32>,
    /// The window's waker, which the terminal's reader thread holds to ask for a frame.
    wake: Option<Waker>,
    pub session: Session,
    /// Whether the startup problem reported for the session file (a damaged file, or a
    /// saved folder that is gone) is still standing: the write entering the first folder
    /// now owes lands on the settled flush, and that landing must not take the startup
    /// toast away with it -- it reports a file the entering write has already fixed, so
    /// it keeps the reading time it was shown with.
    session_notice_held: bool,
    pub recorders: BTreeMap<Action, Recorder>,
    /// The `--pick` window's own state: `None` in the ordinary browser.
    pub pick: Option<pick::Pick>,
    pub store: Store,
    pub rows_view: [f32; 4],
    areas: scroll::Areas,
    // The scroll areas' keys, refilled per poll instead of allocated per poll.
    known_areas: Vec<&'static str>,
    pub places_at: BTreeMap<String, PlaceAt>,
    pub drives_at: BTreeMap<String, DriveAt>,
    // Where each path-bar crumb was laid out, by the folder it goes to.
    pub crumbs_at: BTreeMap<PathBuf, [f32; 4]>,
    // Where the terminal pane was laid out, while it is open.
    pub terminal_at: Option<[f32; 4]>,
    // Where an external file drag (from another app) currently rests: the row, place, drive
    // or crumb it would land in, cleared when the drag moves off.
    pub ext_drop_row: Option<String>,
    pub ext_drop_place: Option<String>,
    pub ext_drop_drive: Option<String>,
    pub ext_drop_crumb: Option<PathBuf>,
    // Whether the file drag currently over the window started on one of this window's own
    // drag-out handles: its drops here resolve move-or-copy by volume, as an internal drag
    // does, where another app's drag copies unless it asks to move. `own_drag_pressed` is
    // the row it started on, for drops that act on the dragged rows rather than their paths.
    pub own_drag_out: bool,
    pub own_drag_pressed: Option<String>,
    // Sources this window's own drop targets refused, skipped or never reached during the
    // current own drag-out: the source-side Moved cleanup must leave these standing, or a
    // no-op drop onto their own folder would delete them after the fact.
    pub own_drop_left: Vec<PathBuf>,
    // The paths an own drag-out actually exported when it started, each with the file
    // identity it had then: the Moved cleanup removes only those, and only while they
    // still name the same entry — never a selection the window grew afterwards, and
    // never a replacement that took a moved path's place.
    pub own_drag_exported: Option<DragExport>,
    pub sections_at: BTreeMap<Section, [f32; 4]>,
    pub name_at: BTreeMap<String, f32>,
    pub kind_width: f32,
    pub size_width: f32,
    pub date_width: f32,
    scan: Latest<Scan>,
    // Big name/kind header sorts, computed on a worker and landed in poll like a scan.
    sorter: sort::Sorter,
    watch: Watch,
    // A watcher that opened while a search parked the rows or an archive owned the list: the
    // one read it asks for still waits for a frame that shows the folder itself.
    reconcile_owed: bool,
    // When a watcher change is due its one coalesced reload, and when the first change of
    // the current storm arrived: the reload waits for a quiet spell, but never past about
    // a second from that first change, so ceaseless churn cannot starve the refresh.
    watch_reload_due: Option<std::time::Instant>,
    watch_reload_first: Option<std::time::Instant>,
    // The frames that took far too long, so the next freeze leaves a line in the log.
    stalls: Stalls,
    pending_select: Option<(Vec<String>, bool)>,
    /// The search query `apply_filter` last ran with, so a cleared or replaced query can
    /// retire a selection that search parked instead of letting it land afterwards.
    search_applied: String,
    pending_reveal: Option<String>,
}

/// Rune hears the window go off screen and come back. Its visibility events arrive even when no
/// frame runs, which is what lets a hidden stretch be measured and handed back.
pub fn on_visibility(s: &mut App, visible: bool, _: &mut Tx) {
    s.window_visibility(visible);
}

/// Rune hears the window close, including the window manager's close button: a picker that had
/// not decided is cancelled.
pub fn on_close(s: &mut App, _: &mut Tx) {
    s.pick_closed();
}

impl App {
    pub fn new() -> App {
        let request = pick::request();
        let session = Session::load();
        // A picker starts where its request says, even when the browser would reopen the folder
        // it was left in. Only a picker without a start of its own consults the command line:
        // with one, the folder it names and any file it selects are both discarded — the start
        // fallback and the selection below never read them — so `start_location`, and the one
        // stat it pays when a bare word names a place, is not called at all. The browser
        // always consults it, for its start folder and its selected file alike.
        let command_line = match &request {
            Some(request) if request.start.is_some() => None,
            _ => start_location(),
        };
        // A file named on the command line selects its row in the picker too, when no
        // `--in` overrode the start: the browser does this, and the dialog should start
        // on the file the caller named rather than merely beside it.
        let pick_file = match &request {
            Some(request) if request.start.is_none() => {
                command_line.as_ref().and_then(|(_, name)| name.clone())
            }
            _ => None,
        };
        let mut app = match &request {
            Some(request) => {
                // No `--in` of its own: a folder named on the command line is the start, as it
                // is for the browser below, rather than the default folder.
                let start = request
                    .start
                    .clone()
                    .or_else(|| command_line.as_ref().map(|(dir, _)| dir.clone()))
                    .unwrap_or_else(default_location);
                App::open_in(start, session, Some(pick::Pick::new(request)), None)
            }
            None => {
                // Without a folder on the command line, the window reopens where it was left.
                // That check stats the saved folder once; its answer rides into `open_in` so
                // reporting a dropped folder does not stat the same (gone) folder again.
                let (start, saved_is_dir) = match &command_line {
                    Some((dir, _)) => (dir.clone(), None),
                    None => {
                        let saved_is_dir = session.folder().map(|path| crate::vfs::is_dir(path));
                        let start = session
                            .folder()
                            .filter(|_| saved_is_dir == Some(true))
                            .map(Path::to_path_buf)
                            .unwrap_or_else(default_location);
                        (start, saved_is_dir)
                    }
                };
                App::open_in(start, session, None, saved_is_dir)
            }
        };
        let selected_file = match &request {
            None => command_line.as_ref().and_then(|(_, name)| name.clone()),
            Some(_) => pick_file,
        };
        if let Some(name) = selected_file {
            app.pending_select = Some((vec![entry::row_id(None, &name)], false));
        }
        app
    }

    fn open_in(
        path: PathBuf,
        session: Session,
        pick: Option<pick::Pick>,
        saved_is_dir: Option<bool>,
    ) -> App {
        let store = Store::open();
        let (config, config_problems) = Settings::from_doc(store.doc(config::CONFIG));
        let (keybinds, keybinds_problems) =
            actions_kdl::keybinds::read(store.doc(config::KEYBINDS));
        let mut app = App::blank(config, store, keybinds);
        // Captured from the reads above, at this store's generations, so the
        // `reload_rules` below raises them without walking the files again.
        app.capture_config_problems(config_problems);
        app.capture_keybinds_problems(keybinds_problems);
        app.session = session;
        // Before the first folder is entered, so opening it writes no session or view state.
        app.pick = pick;
        if let Some([kind, size, date]) = app.session.columns() {
            app.kind_width = kind.clamp(80.0, 320.0);
            app.size_width = size.clamp(64.0, 320.0);
            app.date_width = date.clamp(100.0, 420.0);
        }
        if let Some(height) = app.session.pane() {
            app.term.set_height(height);
        }
        if let Some(width) = app.session.sidebar_width() {
            app.sidebar = app.sidebar.with_width(width);
        }
        if let Some(width) = app.session.inspector_width() {
            app.inspector = app.inspector.with_width(width);
        }
        if let Some(open) = app.session.sidebar_open() {
            app.sidebar.set_open(open);
        }
        // Entering the first folder replaces the saved folder in memory (the write it
        // owes lands settled, clearing the error the file carried): capture both before
        // that, and report the capture after, so a damaged session or a saved folder
        // that is gone is not silent. A picker opens where its request says, not where
        // the browser was left, so neither capture is taken there: the saved-folder
        // half would stat the saved folder (pick mode hands it no known answer) purely
        // for a notice the dialog should not show, and the folder it names is never the
        // one being opened. Its only consumer is the session notice below, which a
        // picker likewise does not raise for the capture.
        let session_problem = if app.pick.is_some() {
            None
        } else {
            app.session.error().map(str::to_owned).or_else(|| {
                app.session
                    .dropped_folder(&path, saved_is_dir)
                    .map(|folder| {
                        format!(
                            "The saved folder {} is no longer a folder, so the window opened in \
                             the default folder.",
                            folder.display()
                        )
                    })
            })
        };
        app.views = Views::load();
        app.places = Places::load();
        // A picker never mounts or unmounts a drive and lives only until the user answers.
        // Probing from the first poll would run `lsblk`/`diskutil`/PowerShell in competition
        // with the gating first folder scan, so a picker with no saved volume place probes
        // never and stays inactive-shaped — the blank app's shape, whose `poll` and
        // `next_refresh` are no-ops and whose sidebar shows no Drives section. One with a
        // saved volume favourite holds its probe until the first listing lands (`poll`
        // releases it): resolving that favourite's drive id to its current mountpoint
        // needs the probe's answer, but only deferred, and the picker's mount guards
        // still keep it from mounting anything. Until the probe lands a volume place
        // opens at its stored path, as it does whenever no probe found the drive.
        app.drives = if app.pick.is_some() {
            if app.places.has_volume_place() {
                Drives::load_held()
            } else {
                Drives::default()
            }
        } else {
            Drives::load()
        };
        app.reload_rules();
        app.history.push(Location::Folder(path.clone()));
        app.at = 0;
        app.enter(path);
        let session_error = session_problem.or_else(|| app.session.error().map(str::to_owned));
        app.session_notice_held = session_error.is_some();
        for (file, error) in [
            (crate::session::FILE, session_error),
            (crate::views::FILE, app.views.error().map(str::to_owned)),
            (crate::places::FILE, app.places.error().map(str::to_owned)),
        ] {
            app.report_state(file, error);
        }
        app
    }

    #[cfg(test)]
    pub fn open_with(path: PathBuf, config: Settings) -> App {
        let mut app = App::blank(config, Store::none(), Keybinds::defaults());
        app.history.push(Location::Folder(path.clone()));
        app.at = 0;
        app.enter(path);
        app
    }

    fn blank(config: Settings, store: Store, keybinds: Keybinds) -> App {
        let recorders = Keybinds::recorders();
        let mut inspector = PaneState::new(286.0).range(232.0, 420.0);
        inspector.set_open(config.inspector);
        let layout = if config.grid {
            Layout::Grid
        } else {
            Layout::List
        };
        App {
            cwd: PathBuf::new(),
            #[cfg(not(target_arch = "wasm32"))]
            archive: None,
            listing: Listing::default(),
            previewed: None,
            sort: ("name".to_owned(), SortDir::Ascending),
            layout,
            layout_cut: true,
            marquee: None,
            file_drag: None,
            drop_row_cache: std::cell::RefCell::new(None),
            clipboard: None,
            typeahead: String::new(),
            typeahead_at: None,
            preview: None,
            preview_image: None,
            preview_error: None,
            previews: preview::Previewer::default(),
            thumbs: thumbs::Thumbs::default(),
            system_icons: SystemIcons::default(),
            folder_size: None,
            sizer: size::Sizer::default(),
            reads: reading::Reader::default(),
            finder: find::Finder::default(),
            sidebar: PaneState::new(212.0).range(176.0, 330.0),
            inspector,
            search: TextEdit::new(""),
            show_hidden: config.show_hidden,
            history: Vec::new(),
            at: 0,
            error: None,
            deferred_error: None,
            sheet: None,
            menu: None,
            menu_rules: false,
            empty_menu: None,
            header_menu: None,
            place_menu: None,
            drive_menu: None,
            place_rename: None,
            settings: None,
            palette: None,
            config,
            rules: Rules::default(),
            rule_error: None,
            rule_drag: RuleDrag::default(),
            rule_picker: None,
            rule_reveal: None,
            rule_query: None,
            rule_edit: None,
            rule_delete_ask: None,
            rule_dragged: false,
            visit: Resolved::default(),
            views: Views::default(),
            places: Places::default(),
            drives: Drives::default(),
            favourites_drag: Reorder::new().gap(PLACE_ROW_GAP),
            locations_drag: Reorder::new().gap(PLACE_ROW_GAP),
            notices: Notices::default(),
            notice_over: false,
            pointer_at: None,
            notice_at: [0.0; 4],
            started: Instant::now(),
            keybinds,
            config_problem: None,
            config_problem_generation: 0,
            keybinds_problem: None,
            keybinds_problem_generation: 0,
            term: rune_tty::Terminal::new(),
            dark: std::cell::Cell::new(true),
            scale: std::cell::Cell::new(1.0),
            wake: None,
            session: Session::default(),
            session_notice_held: false,
            pick: None,
            recorders,
            store,
            rows_view: [0.0; 4],
            areas: scroll::Areas::default(),
            known_areas: Vec::new(),
            places_at: BTreeMap::new(),
            drives_at: BTreeMap::new(),
            crumbs_at: BTreeMap::new(),
            terminal_at: None,
            ext_drop_row: None,
            ext_drop_place: None,
            ext_drop_drive: None,
            ext_drop_crumb: None,
            own_drag_out: false,
            own_drag_pressed: None,
            own_drop_left: Vec::new(),
            own_drag_exported: None,
            sections_at: BTreeMap::new(),
            name_at: BTreeMap::new(),
            kind_width: 150.0,
            size_width: 92.0,
            date_width: 158.0,
            scan: Latest::default(),
            sorter: sort::Sorter::default(),
            watch: Watch::default(),
            reconcile_owed: false,
            watch_reload_due: None,
            watch_reload_first: None,
            stalls: Stalls::default(),
            pending_select: None,
            search_applied: String::new(),
            pending_reveal: None,
        }
    }

    pub fn reload_rules(&mut self) {
        if let Some(error) = self.store.error(config::CONFIG) {
            self.rule_error = Some(error.to_owned());
        }
        let outcome = self.store.doc(config::CONFIG).map(Rules::parse);
        match outcome {
            Some(Ok(rules)) => {
                self.rules = rules;
                if self.store.error(config::CONFIG).is_none() {
                    self.rule_error = None;
                }
            }
            Some(Err(error)) => {
                // A file the schema refuses leaves no rules, at startup or on a reload alike:
                // keeping the last good set would let a broken edit go on ruling.
                self.rules = Rules::default();
                self.rule_error = Some(error);
            }
            None => {}
        }
        self.refresh_codec_problems();
        self.raise_config_notices();
    }

    /// The skipped-entry message the codecs returned for `problems`, exactly as the old
    /// separate validation walk joined them: one string, `; ` between entries.
    fn joined_problems(problems: Vec<String>) -> Option<String> {
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    fn capture_config_problems(&mut self, problems: Vec<String>) {
        self.config_problem_generation = self.store.generation(config::CONFIG);
        self.config_problem = Self::joined_problems(problems);
    }

    fn capture_keybinds_problems(&mut self, problems: Vec<String>) {
        self.keybinds_problem_generation = self.store.generation(config::KEYBINDS);
        self.keybinds_problem = Self::joined_problems(problems);
    }

    /// Re-reads the skipped entries only when the store's documents have moved on since
    /// they were captured: a `reload_rules` after the store was replaced, or after a UI
    /// write through `store.edit` (a rule save, a setting toggle) changed a document
    /// without going through `apply_config`. The values are discarded either way —
    /// `reload_rules` never re-read settings or chords, only rules — so what is
    /// refreshed here is only what the toasts report. A capture from the reads in
    /// `open_in` or `apply_config` stands, and startup walks each file once.
    fn refresh_codec_problems(&mut self) {
        if self.config_problem_generation != self.store.generation(config::CONFIG) {
            let (_, problems) = Settings::from_doc(self.store.doc(config::CONFIG));
            self.capture_config_problems(problems);
        }
        if self.keybinds_problem_generation != self.store.generation(config::KEYBINDS) {
            let (_, problems) =
                actions_kdl::keybinds::read::<Action>(self.store.doc(config::KEYBINDS));
            self.capture_keybinds_problems(problems);
        }
    }

    pub fn raise_config_notices(&mut self) {
        let mut found = Vec::new();
        for name in [config::CONFIG, config::KEYBINDS] {
            if let Some(problem) = self.store.problem(name) {
                found.push(Notice::new(
                    name,
                    format!("{name} does not parse"),
                    problem.detail.clone(),
                    problem.report.clone(),
                ));
            }
        }
        // Entries a codec skips are reported too, one message per file naming each bad entry,
        // while the codec's defaults still stand in for them: the message is the one the
        // codec returned when it read the file, captured with the values it set. A file
        // that does not parse reports that instead (its loaded document is the last one
        // that did), and a refused rule folds any settings problems into its own message
        // below, so a file raises one toast however many of its entries are wrong.
        let config_semantic = if self.store.problem(config::CONFIG).is_none() {
            self.config_problem.clone()
        } else {
            None
        };
        if self.rule_error.is_none()
            && let Some(detail) = config_semantic.clone()
        {
            let report = config::schema_problem(
                config::CONFIG,
                self.store.path(config::CONFIG).as_deref(),
                &detail,
            );
            found.push(Notice::new(
                config::CONFIG,
                format!("{} has an entry it cannot read", config::CONFIG),
                detail,
                report,
            ));
        }
        if self.store.problem(config::KEYBINDS).is_none()
            && let Some(detail) = self.keybinds_problem.clone()
        {
            let report = config::schema_problem(
                config::KEYBINDS,
                self.store.path(config::KEYBINDS).as_deref(),
                &detail,
            );
            found.push(Notice::new(
                config::KEYBINDS,
                format!("{} has an entry it cannot read", config::KEYBINDS),
                detail,
                report,
            ));
        }
        if let Some(error) = self.rule_error.clone() {
            let detail = match &config_semantic {
                Some(extra) => format!("{error}; {extra}"),
                None => error,
            };
            let report = config::schema_problem(
                config::CONFIG,
                self.store.path(config::CONFIG).as_deref(),
                &detail,
            );
            found.push(Notice::new(
                config::CONFIG,
                format!("{} has a rule it cannot read", config::CONFIG),
                detail,
                report,
            ));
        }
        // The config's own toasts follow the files they report on; everything else (a terminal
        // notification, say) is not this pass's to clear.
        let stale: Vec<u64> = self
            .notices
            .entries()
            .iter()
            .filter(|entry| {
                matches!(entry.options.file, config::CONFIG | config::KEYBINDS)
                    && !found
                        .iter()
                        .any(|problem| problem.file == entry.options.file)
            })
            .map(|entry| entry.id)
            .collect();
        for id in stale {
            self.dismiss_notice(id);
        }
        for notice in found {
            let unchanged = self.notices.entries().iter().any(|entry| {
                entry.options.file == notice.file && entry.options.report == notice.report
            });
            if !unchanged {
                self.show_notice(notice);
            }
        }
    }

    /// Puts a notice on the stack. Showing a key that is already there updates that toast in
    /// place and starts its time again, so a repeated report never stacks a second copy.
    pub(crate) fn show_notice(&mut self, notice: Notice) {
        let key = notice.key();
        let secs = notice.secs();
        let now = self.toast_now();
        // A press that emptied the stack keeps it held: no release will arrive for the toast
        // that is gone, and the next one would show already paused. An empty stack holds
        // nothing, so let go of it before it takes a new toast.
        if self.notices.entries().is_empty() && self.notices.stack() != ToastStackState::Collapsed {
            self.notices.step(ToastEvent::PointerLeft { now });
            self.notices.step(ToastEvent::Released { now });
        }
        self.notices.step(ToastEvent::Shown {
            key,
            options: notice,
            secs,
            now,
        });
        self.hold_notice_hover(now);
    }

    /// Says the pointer still rests on the stack, so the kit pauses it even when a close
    /// collapsed it down to one toast or a replacement never left the pointer. A stack that
    /// emptied keeps the hover until the pointer moves away, which is where the next toast
    /// mounts too.
    fn hold_notice_hover(&mut self, now: f64) {
        if self.notice_under_pointer() && !self.notices.entries().is_empty() {
            self.notices.step(ToastEvent::PointerOver { now });
        }
    }

    /// The pointer moved to a window point.
    pub(crate) fn notice_pointer(&mut self, at: rune::PointerPress) {
        self.pointer_at = Some((at.x, at.y));
    }

    /// The pointer left the window: nothing of ours is under it, and the remembered point
    /// would otherwise make a later toast look hovered.
    pub(crate) fn notice_pointer_left(&mut self) {
        self.pointer_at = None;
        self.notice_over = false;
    }

    /// The toast stack laid out at `rect`, where the next toast mounts even if the stack is
    /// empty when it arrives. A stack whose bounds move under a still pointer settles the
    /// hover itself, because no hover event follows a bounds change: one that grew under the
    /// pointer pauses and keeps the time each toast had, and one that shrank out from under it
    /// counts again. A held press or a hidden window keeps its pause through either event.
    /// Returns the first timer now due, so the caller can ask for its frame.
    pub(crate) fn notice_rect(&mut self, rect: [f32; 4]) -> Option<f64> {
        if self.notice_at == rect {
            return None;
        }
        self.notice_at = rect;
        if self.notices.entries().is_empty() {
            return None;
        }
        let now = self.toast_now();
        let event = if self.notice_under_pointer() {
            ToastEvent::PointerOver { now }
        } else {
            ToastEvent::PointerLeft { now }
        };
        self.notices.step(event);
        self.notices.next_due()
    }

    /// The toast stack laid out at `rect`: settles its hover against the new bounds and asks
    /// for the frame the earliest running timer needs, which this late in the frame no poll
    /// has asked for.
    pub(crate) fn notice_layout(&mut self, rect: [f32; 4], tx: &mut rune::Tx) {
        // An unchanged rect asks for nothing: the poll's keyed toast wake stands. A
        // changed one re-asks under the same key (a slide lays out every frame), or
        // cancels it when no timer is running any more.
        let changed = self.notice_at != rect;
        if let Some(due) = self.notice_rect(rect) {
            tx.wake_after_key(
                scrolling::TOAST_WAKE,
                std::time::Duration::from_secs_f64((due - self.toast_now()).max(0.0)),
            );
        } else if changed {
            tx.cancel_wake(scrolling::TOAST_WAKE);
        }
    }

    /// Forgets the hover once an emptied stack has stayed gone through a poll: it leaves the
    /// screen with that frame, and no leave event can reach it there.
    pub(crate) fn forget_empty_notice_hover(&mut self) {
        if self.notices.entries().is_empty() {
            self.notice_over = false;
        }
    }

    /// Whether the pointer rests on the stack's place: its own point once it has moved, or
    /// the kit's hover state before that.
    fn notice_under_pointer(&self) -> bool {
        let Some((x, y)) = self.pointer_at else {
            return self.notice_over;
        };
        let [rx, ry, rw, rh] = self.notice_at;
        rw > 0.0 && rh > 0.0 && x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
    }

    pub fn copy_notice(&mut self, id: u64, tx: &mut Tx) {
        let now = self.toast_now();
        let Some(entry) = self
            .notices
            .entries_mut()
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return;
        };
        tx.copy(entry.options.clipboard());
        entry.options.copied = true;
        let key = entry.key.clone();
        let options = entry.options.clone();
        self.notices.step(ToastEvent::Shown {
            key,
            secs: options.secs(),
            options,
            now,
        });
    }

    pub fn dismiss_notice(&mut self, id: u64) {
        let now = self.toast_now();
        self.notices
            .step(ToastEvent::Dismissed { id: Some(id), now });
        // The kit collapses a stack that drops to its last toast, but the pointer may still
        // rest on it: keep the survivor's remaining time paused until the pointer really
        // leaves.
        self.hold_notice_hover(now);
    }

    /// Takes away every toast a file raised.
    fn dismiss_file(&mut self, file: &'static str) {
        let ids: Vec<u64> = self
            .notices
            .entries()
            .iter()
            .filter(|entry| entry.options.file == file)
            .map(|entry| entry.id)
            .collect();
        for id in ids {
            self.dismiss_notice(id);
        }
    }

    /// A toast's reading time runs only while the window shows, as the kit's toast stack does:
    /// hiding pauses every timer, and showing starts each again with what it had left.
    pub fn window_visibility(&mut self, visible: bool) {
        let now = self.toast_now();
        let page = if visible {
            ToastPage::Shown
        } else {
            ToastPage::Hidden
        };
        self.notices.step(ToastEvent::Page { page, now });
    }

    /// The pointer came onto the stack or left it. The stack expands under it, and every toast's
    /// timer waits while it is there.
    pub fn notice_hover(&mut self, over: bool) {
        self.notice_over = over;
        let now = self.toast_now();
        let event = if over {
            ToastEvent::PointerOver { now }
        } else {
            ToastEvent::PointerLeft { now }
        };
        self.notices.step(event);
    }

    /// A press that began on the stack is held until it lets go, so a toast keeps its time while
    /// the reader is pointing at something in it.
    pub fn notice_press(&mut self, down: bool) {
        let now = self.toast_now();
        let event = if down {
            ToastEvent::Pressed { now }
        } else {
            ToastEvent::Released { now }
        };
        self.notices.step(event);
    }

    /// The app's monotonic clock in seconds, which the toast stack times by.
    pub(crate) fn toast_now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Surfaces a state file's last problem and clears it once the file is written again.
    pub(super) fn report_state(&mut self, file: &'static str, error: Option<String>) {
        self.report(file, format!("Couldn’t use {file}"), error, false);
    }

    /// Says why the drive list is empty, once: a machine where the probe's command is blocked
    /// would otherwise show an empty section forever. The notice waits for a working probe
    /// instead of fading, and a repeated failure is not raised twice, so a dismissed toast stays
    /// dismissed.
    fn report_drives(&mut self, error: Option<String>) {
        self.report("drives", "Couldn’t list drives".to_owned(), error, true);
    }

    /// Says why this folder's changes can't be watched, once: a folder left silently
    /// unwatched would keep showing a stale listing with nothing to say so. The notice waits
    /// for a watcher that opens instead of fading, and a repeated failure is not raised
    /// twice, so a dismissed toast stays dismissed.
    fn report_watch(&mut self, error: Option<String>) {
        self.report(
            "watch",
            "Couldn’t watch this folder".to_owned(),
            error,
            true,
        );
    }

    /// Surfaces a problem under `title` and clears it once the state is written again. A
    /// repeated error is not raised twice, so a dismissed toast stays dismissed.
    fn report(&mut self, file: &'static str, title: String, error: Option<String>, sticky: bool) {
        let Some(detail) = error else {
            self.dismiss_file(file);
            return;
        };
        let unchanged = self
            .notices
            .entries()
            .iter()
            .any(|entry| entry.options.file == file && entry.options.detail == detail);
        if unchanged {
            return;
        }
        let mut notice = Notice::new(file, title, detail.clone(), detail);
        if sticky {
            notice = notice.sticky();
        }
        self.show_notice(notice);
    }

    pub(super) fn save_session(&mut self, save: impl FnOnce(&mut Session)) {
        // A picker keeps no state: it is a dialog, not a place the browser was left in.
        if self.pick.is_some() {
            return;
        }
        save(&mut self.session);
        let error = self.session.error().map(str::to_owned);
        self.report_state(crate::session::FILE, error);
    }

    pub fn apply_config(&mut self) {
        if self.rule_edit.is_some() {
            self.rule_edit = None;
            self.rule_query = Some(
                "The config file changed on disk, so the rule editor closed. Open the rule \
                 again to keep editing."
                    .to_owned(),
            );
        }
        self.rule_delete_ask = None;
        let (config, config_problems) = Settings::from_doc(self.store.doc(config::CONFIG));
        self.config = config;
        self.capture_config_problems(config_problems);
        let (keybinds, keybinds_problems) =
            actions_kdl::keybinds::read(self.store.doc(config::KEYBINDS));
        self.keybinds = keybinds;
        self.capture_keybinds_problems(keybinds_problems);
        self.recorders = Keybinds::recorders();
        self.inspector.set_open(self.config.inspector);
        self.reload_rules();
        self.reload();
    }

    pub fn rule_presentation(&self) -> Resolved {
        // A search parks the folder's rows while its matches are on screen; a rule that counts a
        // folder's items counts those rows, not the matches.
        self.rules.resolve(&self.cwd, self.listing.folder_len())
    }

    #[cfg(test)]
    pub(crate) fn selected(&self) -> Option<&str> {
        self.listing.focused()
    }

    fn apply_rules(&mut self) {
        let rule = self.rule_presentation();
        let remembered = self.views.get(&self.cwd);
        let resolved = self.visit.or(rule).or(remembered);
        self.layout = resolved.layout.unwrap_or(if self.config.grid {
            Layout::Grid
        } else {
            Layout::List
        });
        let sort = resolved.sort.unwrap_or(SortKey::Name);
        self.sort = (
            sort.as_str().to_owned(),
            resolved.direction.unwrap_or(SortDir::Ascending),
        );
        self.show_hidden = resolved.show_hidden.unwrap_or(self.config.show_hidden);
    }

    // Each remember writes only the slots its caller changed, merged over the folder's
    // remembered entry: a value the current presentation merely inherited — from a rule, or
    // from the last visit — must not be frozen into the views file by an unrelated toggle,
    // or it would outvote the rule (and the global setting) on the next visit.
    fn remember_layout(&mut self) {
        if self.pick.is_some() {
            // A picker changes nothing on disk, the views file included. The dialog keeps what
            // was chosen for it all the same: a config reload while it is open must not put the
            // rules' presentation back under the rows. Only the dialog records a visit: in the
            // browser a click is what the folder's rule, if it has one, gets to overrule.
            self.visit.layout = Some(self.layout);
            return;
        }
        let mut resolved = self.views.get(&self.cwd);
        resolved.layout = Some(self.layout);
        self.views.set(&self.cwd, resolved);
        let error = self.views.error().map(str::to_owned);
        self.report_state(crate::views::FILE, error);
    }

    fn remember_sort(&mut self) {
        let sort = SortKey::from_column(&self.sort.0).unwrap_or(SortKey::Name);
        if self.pick.is_some() {
            // As `remember_layout`: the dialog records a visit, never a view.
            self.visit.sort = Some(sort);
            self.visit.direction = Some(self.sort.1);
            return;
        }
        let mut resolved = self.views.get(&self.cwd);
        resolved.sort = Some(sort);
        resolved.direction = Some(self.sort.1);
        self.views.set(&self.cwd, resolved);
        let error = self.views.error().map(str::to_owned);
        self.report_state(crate::views::FILE, error);
    }

    fn save_setting(&mut self, changed: crate::settings::Setting) {
        // A picker changes nothing on disk, the config file included: the toolbar's inspector
        // toggle, a column kept from the header menu and a setting in the settings pane all move
        // for the dialog without being written down.
        if self.pick.is_some() {
            return;
        }
        let _ = self
            .store
            .edit(config::CONFIG, |doc| self.config.write(doc, changed));
    }

    pub fn watch(&mut self, wake: Waker) {
        self.watch.start(&self.cwd, wake);
    }

    /// Marks the start of a frame for the stall log. The poll hook runs before the frame's input,
    /// its handlers and its view, so a freeze anywhere in them is timed.
    pub fn frame_begins(&mut self) {
        self.stalls.begin(&self.cwd);
        self.save_settled_panes();
    }

    /// Writes the side panes' widths and the sidebar's openness down once they have settled.
    /// The panes' grips are the kit's, so no handler of ours hears a release: a drag reports
    /// itself by holding its pane's grip, and the first frame that finds no grip held with
    /// widths the session does not already say is the settled one. Keyboard steps, double-click
    /// resets and the sidebar toggle change no grip either, and settle the same way.
    fn save_settled_panes(&mut self) {
        if self.sidebar.is_resizing() || self.inspector.is_resizing() {
            return;
        }
        let sidebar = self.sidebar.width();
        let inspector = self.inspector.width();
        let open = self.sidebar.is_open();
        // What the session would restore where it saved nothing: each pane's default width,
        // and a sidebar shown, as a fresh pane starts. Untouched panes write nothing.
        let saved = (
            self.session
                .sidebar_width()
                .unwrap_or_else(|| self.sidebar.default_width()),
            self.session
                .inspector_width()
                .unwrap_or_else(|| self.inspector.default_width()),
            self.session.sidebar_open().unwrap_or(true),
        );
        if (sidebar, inspector, open) == saved {
            return;
        }
        self.save_session(|session| session.remember_panes(sidebar, inspector, open));
    }

    /// Reports the frame that just built, when it took far longer than a frame should.
    pub fn frame_built(&self) {
        self.stalls.end(&self.cwd);
    }

    /// Whether a folder's size is still being walked, so the inspector can say so.
    pub fn folder_size_pending(&self) -> bool {
        self.sizer.is_pending()
    }

    /// Whether the landed folder walk skipped anything unreadable, so its size is a floor.
    pub fn folder_size_incomplete(&self) -> bool {
        self.sizer.incomplete()
    }

    #[cfg(test)]
    pub(crate) fn watchers(&self) -> usize {
        self.watch.watchers()
    }

    /// How many folder-size walks the app has called off, so a test can see a filter end one.
    #[cfg(test)]
    pub(crate) fn size_walks_called_off(&self) -> usize {
        self.sizer.called_off()
    }

    /// The desktop icon theme's picture for a row, when the setting asks for one.
    pub fn system_icon(&self, entry: &Entry) -> Option<rune::Image> {
        if !self.config.system_icons {
            return None;
        }
        self.system_icons.image(entry)
    }

    /// The image cache a window gets in `setup`, for tests that run without one.
    #[cfg(test)]
    pub(crate) fn use_images(&mut self, cache: rune::ImageCache) {
        let cache = std::sync::Arc::new(cache);
        self.previews.attach(cache.clone());
        self.thumbs.attach(cache.clone());
        self.system_icons.attach(cache);
    }
}

pub fn setup(s: &mut App, wake: Waker) {
    s.wake = Some(wake.clone());
    crate::vfs::set_waker(wake.clone());
    s.sizer.set_waker(wake.clone());
    s.reads.set_waker(wake.clone());
    s.previews.set_waker(wake.clone());
    let cache = std::sync::Arc::new(rune::ImageCache::new(wake.clone()));
    s.previews.attach(cache.clone());
    s.thumbs.set_waker(wake.clone());
    s.thumbs.attach(cache.clone());
    s.system_icons.attach(cache);
    s.scan.set_waker(wake.clone());
    s.sorter.set_waker(wake.clone());
    s.finder.set_waker(wake.clone());
    s.drives.set_waker(wake.clone());
    s.store.watch(wake.clone());
    s.watch(wake);
}
