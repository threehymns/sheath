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
mod settings_search;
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
pub use settings_search::SettingsSearch;
pub use sheets::{Sheet, SheetKind};

use rune::time::Instant;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kdl::KdlDocument;
use rune::{Latest, PointerPress, ScrollPos, Shortcut, TextEdit, Tx, Waker};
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
    // The folder whose contents-ready announcement was last spoken, so a
    // watcher reload of the same folder does not repeat it.
    announced_folder: Option<PathBuf>,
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
    // The menu for a right click that found no row, over the empty space of the list.
    pub empty_menu: Option<PointerPress>,
    // The menu for a right click on the header, to keep or drop a column.
    pub header_menu: Option<PointerPress>,
    pub place_menu: Option<PlaceMenu>,
    pub drive_menu: Option<DriveMenu>,
    pub place_rename: Option<PlaceRename>,
    pub settings: Option<SettingsTab>,
    pub settings_search: SettingsSearch,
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
    /// Whether the current listing is a completed successful folder snapshot, so a visit
    /// override may be pruned against its item count. A pending web placeholder or a failed
    /// read leaves empty rows that do not represent the folder.
    visit_snapshot: bool,
    /// The folder item count from the last completed successful scan, so a rule's item-count
    /// conditions stay stable while a placeholder or failed read leaves empty rows.
    visit_count: Option<usize>,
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
    /// The bottom terminal pane and the shell behind it.
    pub term: rune_tty::Terminal,
    /// The appearance the last frame drew in, so a shell started from a poll gets the same
    /// colours the pane paints with.
    pub dark: std::cell::Cell<bool>,
    /// The device scale: a terminal's cell is a whole number of its pixels.
    pub scale: std::cell::Cell<f32>,
    /// The device scale the previews and thumbnails were last decoded at, so a scale change
    /// between frames re-requests them at the new resolution.
    scale_seen: f32,
    /// The window's waker, which the terminal's reader thread holds to ask for a frame.
    wake: Option<Waker>,
    #[cfg(target_os = "windows")]
    external_open: paths::ExternalOpen,
    pub session: Session,
    pub recorders: BTreeMap<Action, Recorder>,
    /// The `--pick` window's own state: `None` in the ordinary browser.
    pub pick: Option<pick::Pick>,
    pub store: Store,
    pub rows_view: [f32; 4],
    /// The file viewport's last reported scroll position, read by drag and marquee maths.
    files_scroll_at: Rc<Cell<ScrollPos>>,
    /// The settings viewport's last reported scroll position, read by rule reordering so its
    /// preview and drop slot include the page's scroll displacement.
    settings_scroll_at: Rc<Cell<ScrollPos>>,
    /// The offset the poll last saw, so a drag or marquee whose viewport slid asks for a rebuild.
    files_scroll_seen: [f32; 2],
    /// The poll clock of the last edge-scroll step, for its speed times elapsed time.
    drag_scroll_clock: Option<f64>,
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
        // it was left in.
        let command_line = start_location();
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
                        let saved_is_dir = session.folder().map(crate::vfs::is_dir);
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
        let config = Settings::from_doc(store.doc(config::CONFIG));
        let keybinds = actions_kdl::keybinds::read(store.doc(config::KEYBINDS));
        let mut app = App::blank(config, store, keybinds);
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
        // Entering the first folder rewrites the session file, which clears the error it
        // carried and forgets the folder it named: capture both before that, and report the
        // capture after, so a damaged session or a saved folder that is gone is not silent.
        let session_problem =
            Self::session_problem(&app.session, &path, saved_is_dir, app.pick.is_some());
        app.views = Views::load();
        app.places = Places::load();
        app.drives = Drives::load();
        app.reload_rules();
        app.history.push(Location::Folder(path.clone()));
        app.at = 0;
        app.enter(path);
        let session_error = if app.pick.is_some() {
            None
        } else {
            session_problem.or_else(|| app.session.error().map(str::to_owned))
        };
        for (file, error) in [
            (crate::session::FILE, session_error),
            (crate::views::FILE, app.views.error().map(str::to_owned)),
            (crate::places::FILE, app.places.error().map(str::to_owned)),
        ] {
            app.report_state(file, error);
        }
        app
    }

    /// Why the browser's session could not be used, or why its saved folder was dropped, for
    /// the window opening at `path`. A picker keeps no session, so it has none to report.
    fn session_problem(
        session: &Session,
        path: &Path,
        saved_is_dir: Option<bool>,
        picking: bool,
    ) -> Option<String> {
        if picking {
            return None;
        }
        session.error().map(str::to_owned).or_else(|| {
            session.dropped_folder(path, saved_is_dir).map(|folder| {
                format!(
                    "The saved folder {} is no longer a folder, so the window opened in {}.",
                    folder.display(),
                    path.display()
                )
            })
        })
    }

    #[cfg(test)]
    pub fn open_with(path: PathBuf, config: Settings) -> App {
        let mut app = App::blank(config, Store::none(), Keybinds::defaults());
        // This constructor loads no session file, so saving one has no folder to report.
        app.session = Session::unbacked();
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
            announced_folder: None,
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
            empty_menu: None,
            header_menu: None,
            place_menu: None,
            drive_menu: None,
            place_rename: None,
            settings: None,
            settings_search: SettingsSearch::new(),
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
            visit_snapshot: false,
            visit_count: None,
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
            term: rune_tty::Terminal::new(),
            dark: std::cell::Cell::new(true),
            scale: std::cell::Cell::new(1.0),
            scale_seen: 1.0,
            wake: None,
            #[cfg(target_os = "windows")]
            external_open: paths::ExternalOpen::default(),
            session: Session::default(),
            pick: None,
            recorders,
            store,
            rows_view: [0.0; 4],
            files_scroll_at: Rc::new(Cell::new(ScrollPos::default())),
            settings_scroll_at: Rc::new(Cell::new(ScrollPos::default())),
            files_scroll_seen: [0.0; 2],
            drag_scroll_clock: None,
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
        // A file that cannot be read or parsed is the store's problem, not a rule's: its
        // notice carries the syntax or read report. `rule_error` still mirrors it so the
        // rules tab stays read-only while the file is broken, but `raise_config_notices`
        // does not raise a rule toast over the store's notice.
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
        self.settings_search.clear_rule_pulse();
        self.reconcile_settings_selection();
        self.raise_config_notices();
    }

    /// A notice for a config file whose schema refused `detail`, with the file's schema report.
    fn schema_notice(&self, name: &'static str, title: String, detail: String) -> Notice {
        let report = config::schema_problem(name, self.store.path(name).as_deref(), &detail);
        Notice::new(name, title, detail, report)
    }

    pub fn raise_config_notices(&mut self) {
        let mut found = Vec::new();
        for name in [config::CONFIG, config::KEYBINDS] {
            if let Some(problem) = self.store.problem(name) {
                let title = if problem
                    .report
                    .starts_with(&format!("{name} could not be read"))
                {
                    format!("{name} could not be read")
                } else {
                    format!("{name} does not parse")
                };
                found.push(Notice::new(
                    name,
                    title,
                    problem.detail.clone(),
                    problem.report.clone(),
                ));
            }
        }
        // Entries a codec skips are reported too, one message per file naming each bad entry,
        // while the codec's defaults still stand in for them. A file that does not parse
        // reports that instead (its loaded document is the last one that did), and a refused
        // rule folds any settings problems into its own message below, so a file raises one
        // toast however many of its entries are wrong.
        let config_semantic = if self.store.problem(config::CONFIG).is_none() {
            Self::semantic_problem(config::CONFIG, self.store.doc(config::CONFIG))
        } else {
            None
        };
        if self.rule_error.is_none()
            && let Some(detail) = config_semantic.clone()
        {
            found.push(self.schema_notice(
                config::CONFIG,
                format!("{} has an entry it cannot read", config::CONFIG),
                detail,
            ));
        }
        if self.store.problem(config::KEYBINDS).is_none()
            && let Some(detail) =
                Self::semantic_problem(config::KEYBINDS, self.store.doc(config::KEYBINDS))
        {
            found.push(self.schema_notice(
                config::KEYBINDS,
                format!("{} has an entry it cannot read", config::KEYBINDS),
                detail,
            ));
        }
        if let Some(error) = self.rule_error.clone()
            && self.store.problem(config::CONFIG).is_none()
        {
            let detail = match &config_semantic {
                Some(extra) => format!("{error}; {extra}"),
                None => error,
            };
            found.push(self.schema_notice(
                config::CONFIG,
                format!("{} has a rule it cannot read", config::CONFIG),
                detail,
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

    /// What a codec would skip in `doc`, as one message naming each bad entry: an unknown
    /// setting, a setting whose value is not `#true`/`#false`, an unknown command, or a chord
    /// that does not parse. Validation only; the codecs still apply their defaults.
    fn semantic_problem(name: &str, doc: Option<&KdlDocument>) -> Option<String> {
        let doc = doc?;
        let head = if name == config::CONFIG {
            "settings"
        } else if name == config::KEYBINDS {
            "keybinds"
        } else {
            return None;
        };
        let mut problems = Vec::new();
        for node in doc.nodes() {
            if node.name().value() != head {
                continue;
            }
            for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
                let entry = child.name().value();
                if name == config::CONFIG {
                    // Retired settings stay in old files without a notice.
                    if crate::settings::OBSOLETE.contains(&entry) {
                        continue;
                    }
                    if !crate::settings::Setting::ALL
                        .iter()
                        .any(|setting| setting.name() == entry)
                    {
                        problems.push(format!("unknown setting `{entry}`"));
                    } else if child.get(0).and_then(|value| value.as_bool()).is_none() {
                        problems.push(format!("`{entry}` needs #true or #false"));
                    }
                } else if Action::from_id(entry).is_none() {
                    problems.push(format!("unknown command `{entry}`"));
                } else {
                    match child.get(0).and_then(|value| value.as_string()) {
                        None => problems.push(format!("`{entry}` needs a quoted chord")),
                        Some(raw) => {
                            let raw = raw.trim();
                            if !raw.is_empty() && raw.parse::<Shortcut>().is_err() {
                                problems.push(format!("`{entry}` chord `{raw}` does not parse"));
                            }
                        }
                    }
                }
            }
        }
        (!problems.is_empty()).then(|| problems.join("; "))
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
        self.config = Settings::from_doc(self.store.doc(config::CONFIG));
        self.keybinds = actions_kdl::keybinds::read(self.store.doc(config::KEYBINDS));
        self.recorders = Keybinds::recorders();
        self.inspector.set_open(self.config.inspector);
        self.reload_rules();
        self.reload();
    }

    pub fn rule_presentation(&self) -> Resolved {
        // A search parks the folder's rows while its matches are on screen; a rule that counts a
        // folder's items counts those rows, not the matches. A pending web placeholder or a
        // failed read leaves empty rows, so keep the last completed snapshot's count instead.
        let count = if self.visit_snapshot {
            self.listing.folder_len()
        } else {
            self.visit_count
                .unwrap_or_else(|| self.listing.folder_len())
        };
        self.rules.resolve(&self.cwd, count)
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

    /// The device scale images decode at, never below 1x.
    pub(crate) fn image_scale(&self) -> f32 {
        self.scale.get().max(1.0)
    }

    /// Re-decodes the current preview and resets the thumbnail window when the device scale
    /// changed between frames. Returns whether anything was re-asked.
    pub(crate) fn sync_image_scale(&mut self) -> bool {
        let scale = self.image_scale();
        if self.scale_seen == scale {
            return false;
        }
        self.scale_seen = scale;
        self.previews.cancel();
        self.thumbs.set_scale(scale);
        self.refresh_preview_for_scale();
        true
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
    #[cfg(target_os = "windows")]
    s.external_open.set_waker(wake.clone());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::settings::Settings;
    use std::fs;

    fn session_with_folder(folder: &std::path::Path) -> String {
        let mut doc = kdl::KdlDocument::new();
        let mut node = kdl::KdlNode::new("folder");
        node.push(kdl::KdlEntry::new(folder.to_string_lossy().into_owned()));
        doc.nodes_mut().push(node);
        doc.to_string()
    }

    fn app_with_config(text: &str) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(config::CONFIG), text).unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.store = config::Store::at(dir.path().to_path_buf());
        app.reload_rules();
        (app, dir)
    }

    #[test]
    fn a_config_that_does_not_parse_keeps_its_syntax_notice() {
        let (app, _dir) = app_with_config("settings {\n    grid #true\n}\n}\n");
        let notice = app
            .notices
            .entries()
            .iter()
            .find(|entry| entry.options.file == config::CONFIG)
            .expect("the broken file raises a notice");
        assert_eq!(
            notice.options.title, "config.kdl does not parse",
            "the store's syntax notice is not replaced by a rule notice"
        );
        assert!(
            notice.options.report.contains("place: line"),
            "the syntax report survives: {}",
            notice.options.report
        );
    }

    #[test]
    fn a_config_that_cannot_be_read_is_not_titled_does_not_parse() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(config::CONFIG)).unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.store = config::Store::at(dir.path().to_path_buf());
        app.reload_rules();
        let notice = app
            .notices
            .entries()
            .iter()
            .find(|entry| entry.options.file == config::CONFIG)
            .expect("the unreadable file raises a notice");
        assert_eq!(notice.options.title, "config.kdl could not be read");
        assert!(notice.options.detail.contains("Couldn’t read"));
    }

    #[test]
    fn a_dropped_saved_folder_names_the_folder_the_window_opened_in() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("saved");
        let opened = dir.path().join("opened");
        fs::create_dir(&opened).unwrap();
        let session_file = dir.path().join("session.kdl");
        fs::write(&session_file, session_with_folder(&saved)).unwrap();
        let session = Session::at(session_file);
        let problem = App::session_problem(&session, &opened, None, false)
            .expect("a dropped saved folder is reported");
        assert!(problem.contains(&saved.display().to_string()));
        assert!(problem.contains(&opened.display().to_string()));
        assert!(!problem.contains("default folder"));
    }

    #[test]
    fn a_picker_reports_no_session_problem() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("saved");
        let opened = dir.path().join("opened");
        fs::create_dir(&opened).unwrap();
        let session_file = dir.path().join("session.kdl");
        fs::write(&session_file, session_with_folder(&saved)).unwrap();
        let session = Session::at(session_file);
        assert_eq!(App::session_problem(&session, &opened, None, true), None);

        let broken = dir.path().join("broken.kdl");
        fs::write(&broken, "folder {\n").unwrap();
        let session = Session::at(broken);
        assert!(session.error().is_some(), "the session file is damaged");
        assert_eq!(App::session_problem(&session, &opened, None, true), None);
        assert!(
            App::session_problem(&session, &opened, None, false).is_some(),
            "the browser still reports its damaged session"
        );
    }
}
