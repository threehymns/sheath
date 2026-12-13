//! The two files Avar keeps: the keybind overrides and the settings. There is no settings system
//! behind them — a document is read once, one child is rewritten per change, and the rest of the
//! file survives.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kdl::{KdlDocument, KdlEntry, KdlNode};
use rune::Appearance;

/// The file the editor writes, under the platform's config folder for this app.
pub const KEYBINDS: &str = "keybinds.kdl";
/// The file the settings window writes, beside it.
pub const SETTINGS: &str = "settings.kdl";
/// How a tab gives way to the next one: `cut`, `fade`, `slide-horizontal` or
/// `slide-vertical`.
pub const TAB_TRANSITION: &str = "tab-transition";
/// The spring that tab transition runs on, by its Rune motion token name.
pub const TAB_TIMING: &str = "tab-transition-timing";
/// Which edge a sliding tab comes in from: `follow` (the side it sits on in the tab order) or
/// `fixed` (the leading edge, or the top on the vertical axis).
pub const TAB_DIRECTION: &str = "tab-transition-direction";

/// What the settings file can name. A setting the file does not name keeps its default, and
/// saving the default takes the line out instead of writing it down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Setting {
    /// The tabs as a bar across the top of the window, instead of the rail down its side.
    HorizontalTabs,
    /// A header above each pane, naming its folder and offering to split, zoom and close it.
    PaneHeaders,
    /// A slim bar above the panes, with the tab's name.
    TopBar,
}

impl Setting {
    pub const ALL: [Setting; 3] = [
        Setting::HorizontalTabs,
        Setting::PaneHeaders,
        Setting::TopBar,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Setting::HorizontalTabs => "horizontal-tabs",
            Setting::PaneHeaders => "pane-headers",
            Setting::TopBar => "top-bar",
        }
    }

    pub fn default_on(self) -> bool {
        match self {
            Setting::HorizontalTabs => false,
            Setting::PaneHeaders => false,
            Setting::TopBar => false,
        }
    }
}

impl actions::Setting for Setting {
    fn from_name(name: &str) -> Option<Setting> {
        Setting::ALL
            .into_iter()
            .find(|setting| setting.name() == name)
    }

    fn name(self) -> &'static str {
        Setting::name(self)
    }
}

/// Everything the settings file is asked at startup, in one pass. `None` means the file left
/// it at its default; applying defaults stays the caller's, as before.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub horizontal_tabs: Option<bool>,
    pub pane_headers: Option<bool>,
    pub top_bar: Option<bool>,
    pub tab_transition: Option<String>,
    pub tab_timing: Option<String>,
    pub tab_direction: Option<String>,
}

pub struct Store {
    path: PathBuf,
    /// The file as last read or written. `None` until something edits it, so an app that never
    /// records a shortcut never creates the file.
    doc: Option<KdlDocument>,
    error: Option<String>,
    /// The file as read at open did not parse (or could not be read at all): automatic
    /// writes must not replace it, only an edit the user asks for in the window may.
    read_failed: bool,
}

impl Store {
    /// Opens the file at `path`, which reads as absent the first time. Split from
    /// [`Store::open_in`] so resolving the config folder once stays the caller's job.
    pub fn open_at(path: PathBuf) -> Store {
        let mut store = Store {
            path,
            doc: None,
            error: None,
            read_failed: false,
        };
        store.read();
        store
    }

    /// Opens one file of the app's folder under `config_dir` — `dirs::config_dir()` resolved
    /// once by the caller for both files — or the working folder's file when there is none.
    pub fn open_in(config_dir: Option<&Path>, file: &str) -> Store {
        match config_dir {
            Some(dir) => Store::open_at(dir.join("avar").join(file)),
            None => Store::open_at(PathBuf::from(file)),
        }
    }

    fn read(&mut self) {
        match fs::read_to_string(&self.path) {
            Ok(text) => match text.parse::<KdlDocument>() {
                Ok(doc) => self.doc = Some(doc),
                Err(error) => {
                    self.error = Some(error.to_string());
                    self.read_failed = true;
                }
            },
            // No file yet is the normal first run, not an error to show.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.error = Some(error.to_string());
                self.read_failed = true;
            }
        }
    }

    /// The document, or `None` when the file does not exist yet.
    pub fn doc(&self) -> Option<&KdlDocument> {
        self.doc.as_ref()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The switches and choices the file names, in one pass instead of six scans, keeping
    /// both first-wins flavours: a switch takes its first bool-valued entry in any `settings`
    /// block (non-bools skipped); a choice takes its first child in the first block only,
    /// `None` if that child carries no string — no fallthrough.
    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        // The choice flags: a non-string settles at `None`, like unseen in the slot alone.
        let mut seen = [false; 3];
        let mut first_settings = true;
        let Some(doc) = self.doc() else {
            return snapshot;
        };
        for node in doc.nodes() {
            if node.name().value() != "settings" {
                continue;
            }
            let in_first = first_settings;
            first_settings = false;
            let Some(children) = node.children() else {
                continue;
            };
            for child in children.nodes() {
                let name = child.name().value();
                if let Some(setting) = <Setting as actions::Setting>::from_name(name) {
                    let slot = match setting {
                        Setting::HorizontalTabs => &mut snapshot.horizontal_tabs,
                        Setting::PaneHeaders => &mut snapshot.pane_headers,
                        Setting::TopBar => &mut snapshot.top_bar,
                    };
                    if slot.is_none() {
                        *slot = child.get(0).and_then(|entry| entry.as_bool());
                    }
                }
                if in_first {
                    let choice = match name {
                        TAB_TRANSITION => Some((&mut seen[0], &mut snapshot.tab_transition)),
                        TAB_TIMING => Some((&mut seen[1], &mut snapshot.tab_timing)),
                        TAB_DIRECTION => Some((&mut seen[2], &mut snapshot.tab_direction)),
                        _ => None,
                    };
                    if let Some((seen, slot)) = choice
                        && !*seen
                    {
                        *seen = true;
                        *slot = child
                            .get(0)
                            .and_then(|entry| entry.as_string())
                            .map(str::to_owned);
                    }
                }
            }
        }
        snapshot
    }

    /// Writes one setting, taking the line out when it is back at its default.
    pub fn set_setting(&mut self, setting: Setting, on: bool) {
        self.edit(|doc| {
            if on == setting.default_on() {
                actions_kdl::settings::remove(doc, setting);
            } else {
                actions_kdl::settings::write(doc, setting, on);
            }
        });
    }

    /// The appearance the file names, or `None` when it leaves none: the last run's
    /// light/dark and reduced motion, kept for the next launch's seed.
    pub fn appearance(&self) -> Option<Appearance> {
        self.doc.as_ref().and_then(appearance_in_doc)
    }

    /// Writes one choice, taking the line out when it is back at its default.
    pub fn set_choice(&mut self, name: &str, value: &str, default: &str) {
        self.edit(|doc| {
            if value == default {
                remove_setting(doc, name);
            } else {
                write_setting(doc, name, value);
            }
        });
    }

    /// Changes the document and writes it back through a temporary file, keeping the last
    /// failure for the editor's footer.
    pub fn edit(&mut self, change: impl FnOnce(&mut KdlDocument)) {
        let mut doc = self.doc.take().unwrap_or_default();
        change(&mut doc);
        self.doc = Some(doc);
        match self.write() {
            Ok(()) => {
                self.error = None;
                // The file on disk is the document just written, repaired by the edit
                // that asked for the write: automatic writes may touch it again.
                self.read_failed = false;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn write(&self) -> Result<(), String> {
        if let Some(dir) = self.path.parent()
            && !dir.as_os_str().is_empty()
        {
            fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let text = self
            .doc
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        let temporary = self.path.with_extension("kdl.tmp");
        fs::write(&temporary, text).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            error.to_string()
        })?;
        // A failed rename leaves no temporary behind, as Sheath's atomic write does: the
        // config folder is the user's, not a litter tray for half-written settings.
        fs::rename(&temporary, &self.path).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            error.to_string()
        })
    }
}

#[cfg(target_os = "linux")]
fn config_path(file: &str) -> PathBuf {
    dirs::config_dir()
        .map(|dir| dir.join("avar").join(file))
        .unwrap_or_else(|| PathBuf::from(file))
}

/// The appearance a document names, from its first `appearance` node whose properties are
/// typed as they should be. An absent `dark` is `None` (the desktop says neither), an
/// absent `reduced-motion` is no reduced motion, and a node with neither names nothing.
fn appearance_in_doc(doc: &KdlDocument) -> Option<Appearance> {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "appearance")
        .find_map(|node| {
            let dark = node.get("dark");
            let reduced_motion = node.get("reduced-motion");
            if dark.is_none() && reduced_motion.is_none() {
                return None;
            }
            if dark.is_some_and(|entry| entry.as_bool().is_none())
                || reduced_motion.is_some_and(|entry| entry.as_bool().is_none())
            {
                return None;
            }
            Some(Appearance {
                dark: dark.and_then(|entry| entry.as_bool()),
                reduced_motion: reduced_motion
                    .and_then(|entry| entry.as_bool())
                    .unwrap_or(false),
            })
        })
}

/// Writes one appearance as the document's `appearance` node, replacing the one it had:
/// `dark` only when the desktop said either way, `reduced-motion` always.
fn write_appearance(doc: &mut KdlDocument, appearance: Appearance) {
    let mut node = KdlNode::new("appearance");
    if let Some(dark) = appearance.dark {
        node.push(KdlEntry::new_prop("dark", dark));
    }
    node.push(KdlEntry::new_prop(
        "reduced-motion",
        appearance.reduced_motion,
    ));
    match doc
        .nodes_mut()
        .iter_mut()
        .find(|existing| existing.name().value() == "appearance")
    {
        Some(slot) => *slot = node,
        None => doc.nodes_mut().push(node),
    }
}

#[cfg(any(target_os = "linux", test))]
fn appearance_seed_at(path: &Path) -> Option<Appearance> {
    let text = fs::read_to_string(path).ok()?;
    let doc: KdlDocument = text.parse().ok()?;
    appearance_in_doc(&doc)
}

/// The last run's appearance from the settings file, to seed Rune with at launch.
#[cfg(target_os = "linux")]
pub fn appearance_seed() -> Option<Appearance> {
    appearance_seed_at(&config_path(SETTINGS))
}

/// An appearance Rune's portal worker kept because it differs from the seed it was given
/// (Rune only calls this on a change): record it for the settings file and let a later
/// poll adopt it, so the file is only ever written from the thread that owns the store.
#[cfg(target_os = "linux")]
pub fn keep_appearance(appearance: Appearance) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    *pending = Some((config_path(SETTINGS), appearance));
}

/// The appearance the keeper last recorded for a settings file, awaiting adoption.
static PENDING: Mutex<Option<(PathBuf, Appearance)>> = Mutex::new(None);

/// Takes an appearance the keeper recorded for this store's own file, remembers it in the
/// window and writes it into the document: the poll that adopts it is the redraw Rune
/// asks for when the answer differs from the seed, so the write rides that frame.
///
/// The write merges into the newest document the file holds, re-read here, so settings
/// another avar instance saved since this one opened are not reverted by an appearance
/// change in this one: only the `appearance` node is this instance's to write, and the
/// re-read narrows the race to the write that follows it. A file that failed to parse
/// when this store opened is left untouched instead, contents and diagnostic alike; a
/// missing file recreates from this store's own document, as an edit would.
pub fn adopt_appearance(store: &mut Store, current: &mut Option<Appearance>) {
    let kept = {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        match pending.as_ref() {
            Some((kept_path, _)) if kept_path.as_path() == store.path() => {
                pending.take().map(|(_, appearance)| appearance)
            }
            _ => None,
        }
    };
    if let Some(appearance) = kept
        && *current != Some(appearance)
    {
        *current = Some(appearance);
        if store.read_failed {
            return;
        }
        let mut doc = match fs::read_to_string(&store.path) {
            Ok(text) => match text.parse::<KdlDocument>() {
                Ok(doc) => doc,
                // Broken since we opened, by another hand: leave it as it is.
                Err(_) => return,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                store.doc.take().unwrap_or_default()
            }
            Err(_) => return,
        };
        write_appearance(&mut doc, appearance);
        store.doc = Some(doc);
        match store.write() {
            Ok(()) => store.error = None,
            Err(error) => store.error = Some(error),
        }
    }
}

/// Rewrites one child of the `settings` block, leaving the rest of the document as it was.
fn write_setting(doc: &mut KdlDocument, name: &str, value: &str) {
    let body = format!("{name} {value:?}");
    let Some(index) = doc
        .nodes()
        .iter()
        .position(|node| node.name().value() == "settings")
    else {
        let text = format!("\nsettings {{\n    {body}\n}}\n");
        if let Ok(parsed) = text.parse::<KdlDocument>()
            && let Some(node) = parsed.nodes().first()
        {
            doc.nodes_mut().push(node.clone());
        }
        return;
    };
    if doc.nodes()[index].children().is_none() {
        let text = format!("settings {{\n    {body}\n}}\n");
        if let Ok(parsed) = text.parse::<KdlDocument>() {
            doc.nodes_mut()[index] = parsed.nodes()[0].clone();
        }
        return;
    }
    let Ok(node) = body.parse::<KdlNode>() else {
        return;
    };
    let Some(children) = doc.nodes_mut()[index].children_mut().as_mut() else {
        return;
    };
    if let Some(slot) = children
        .nodes_mut()
        .iter_mut()
        .find(|child| child.name().value() == name)
    {
        *slot = node;
    } else {
        children.nodes_mut().push(node);
    }
}

fn remove_setting(doc: &mut KdlDocument, name: &str) {
    let Some(settings) = doc
        .nodes_mut()
        .iter_mut()
        .find(|node| node.name().value() == "settings")
    else {
        return;
    };
    if let Some(children) = settings.children_mut().as_mut() {
        children
            .nodes_mut()
            .retain(|child| child.name().value() != name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes the tests that share the one `PENDING` slot, across each whole
    /// setup/adopt/assert sequence: running in parallel they would otherwise
    /// overwrite each other's pending appearance between assignment and adoption.
    static PENDING_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// The snapshot of a store holding `doc`.
    fn snapshot_of(doc: &KdlDocument) -> Snapshot {
        Store {
            path: PathBuf::from(SETTINGS),
            doc: Some(doc.clone()),
            error: None,
            read_failed: false,
        }
        .snapshot()
    }

    #[test]
    fn a_choice_writes_reads_and_removes_beside_the_switches() {
        let mut doc: KdlDocument = "settings {\n    // keep me\n    pane-headers #true\n}\n"
            .parse()
            .unwrap();
        write_setting(&mut doc, TAB_TRANSITION, "fade");
        write_setting(&mut doc, TAB_TIMING, "spring");
        let snapshot = snapshot_of(&doc);
        assert_eq!(snapshot.tab_transition.as_deref(), Some("fade"));
        assert_eq!(snapshot.tab_timing.as_deref(), Some("spring"));
        // The switch beside them reads as a switch, not as a choice.
        assert_eq!(snapshot.pane_headers, Some(true));
        assert_eq!(snapshot.tab_direction, None);

        remove_setting(&mut doc, TAB_TRANSITION);
        let snapshot = snapshot_of(&doc);
        assert_eq!(snapshot.tab_transition, None);
        assert_eq!(snapshot.tab_timing.as_deref(), Some("spring"));
        assert!(doc.to_string().contains("pane-headers #true"));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_rename_takes_its_temporary_file_with_it() {
        let dir =
            std::env::temp_dir().join(format!("avar-config-test-{}-rename", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Renaming a file over a directory fails, which is the rename error under test.
        let path = dir.join("settings.kdl");
        fs::create_dir(&path).unwrap();
        let store = Store {
            path: path.clone(),
            doc: Some(
                "settings {\n    horizontal-tabs #true\n}\n"
                    .parse()
                    .unwrap(),
            ),
            error: None,
            read_failed: false,
        };

        assert!(store.write().is_err());
        let temporary = path.with_extension("kdl.tmp");
        assert!(
            !temporary.exists(),
            "no half-written temporary litters the config folder: {}",
            temporary.display()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_appearance_is_adopted_into_its_own_settings_file() {
        let _pending = PENDING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "avar-config-test-{}-appearance",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.kdl");
        let mut store = Store {
            path: path.clone(),
            doc: Some(
                "settings {\n    horizontal-tabs #true\n}\n"
                    .parse()
                    .unwrap(),
            ),
            error: None,
            read_failed: false,
        };
        let kept = Appearance {
            dark: Some(false),
            reduced_motion: true,
        };
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.clone(), kept));
        let mut current = None;
        adopt_appearance(&mut store, &mut current);

        assert_eq!(current, Some(kept));
        assert_eq!(store.appearance(), Some(kept));
        assert_eq!(
            appearance_seed_at(&path),
            Some(kept),
            "the seed reads it back"
        );
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("horizontal-tabs #true"), "{text}");
        assert!(
            text.contains("appearance dark=#false reduced-motion=#true"),
            "{text}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// An appearance change is automatic, so it must never replace a settings file that
    /// failed to parse at open: the broken text and its diagnostic both stay put, and
    /// only the window takes the appearance.
    #[test]
    fn an_appearance_adopted_over_an_unparseable_file_leaves_it_alone() {
        let _pending = PENDING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "avar-config-test-{}-appearance-broken",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.kdl");
        let broken = "settings {\n    horizontal-tabs #true\n";
        fs::write(&path, broken).unwrap();
        let mut store = Store::open_at(path.clone());
        assert!(
            store.read_failed && store.error.is_some(),
            "the broken file is the store's to report, not to replace"
        );
        let kept = Appearance {
            dark: Some(true),
            reduced_motion: false,
        };
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.clone(), kept));
        let mut current = None;
        adopt_appearance(&mut store, &mut current);

        assert_eq!(current, Some(kept), "the window still takes the appearance");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            broken,
            "the unparseable file is not overwritten"
        );
        assert!(store.error.is_some(), "and its diagnostic stays");

        // An explicit edit in the window is the repair: it writes, clears the
        // diagnostic and the failed-read flag, and automatic writes touch the
        // repaired file again from then on.
        store.set_setting(Setting::TopBar, true);
        assert!(
            !store.read_failed && store.error.is_none(),
            "the repair clears both"
        );
        let later = Appearance {
            dark: Some(false),
            reduced_motion: true,
        };
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.clone(), later));
        adopt_appearance(&mut store, &mut current);
        assert_eq!(current, Some(later));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("top-bar"),
            "the explicit repair is on disk: {text}"
        );
        assert!(
            text.contains("appearance dark=#false reduced-motion=#true"),
            "and the later appearance lands beside it: {text}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Two instances open the same settings file: the appearance one instance adopts
    /// merges into the newest document on disk, so the settings the other instance
    /// saved in between survive its write.
    #[test]
    fn an_appearance_adopted_after_another_instance_saved_keeps_its_settings() {
        let _pending = PENDING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "avar-config-test-{}-appearance-other",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.kdl");
        fs::write(&path, "settings {\n    pane-headers #true\n}\n").unwrap();
        let mut store = Store::open_at(path.clone());
        // Another instance saves over the file while this one stays open.
        fs::write(&path, "settings {\n    horizontal-tabs #true\n}\n").unwrap();
        let kept = Appearance {
            dark: Some(true),
            reduced_motion: false,
        };
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.clone(), kept));
        let mut current = None;
        adopt_appearance(&mut store, &mut current);

        assert_eq!(current, Some(kept));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("horizontal-tabs #true"),
            "the other instance's setting survives: {text}"
        );
        assert!(
            text.contains("appearance dark=#true reduced-motion=#false"),
            "and the appearance lands beside it: {text}"
        );
        assert_eq!(
            store.snapshot().horizontal_tabs,
            Some(true),
            "this instance's document is the merged one"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_choice_makes_the_settings_block_when_the_file_has_none() {
        let mut doc: KdlDocument = "keybinds {\n    new-tab \"ctrl+t\"\n}\n".parse().unwrap();
        write_setting(&mut doc, TAB_TRANSITION, "slide-vertical");
        assert_eq!(
            snapshot_of(&doc).tab_transition.as_deref(),
            Some("slide-vertical")
        );
        assert!(doc.to_string().contains("keybinds"));
    }

    #[test]
    fn a_switch_takes_its_first_bool_value_in_any_settings_block() {
        // Switch flavour: non-bools are skipped, first bool wins, any block counts.
        let doc: KdlDocument =
            "settings {\n    horizontal-tabs \"yes\"\n    pane-headers #true\n    \
            pane-headers #false\n}\nsettings {\n    horizontal-tabs #true\n    top-bar #true\n}\n"
                .parse()
                .unwrap();
        let snapshot = snapshot_of(&doc);
        assert_eq!(snapshot.horizontal_tabs, Some(true));
        assert_eq!(snapshot.pane_headers, Some(true));
        assert_eq!(snapshot.top_bar, Some(true));
    }

    #[test]
    fn a_choice_takes_its_first_child_in_the_first_settings_block_only() {
        // Choice flavour: first block's first child settles it, non-string included.
        let doc: KdlDocument = "settings {\n    tab-transition #true\n    tab-transition \"fade\"\n    \
            tab-transition-timing \"glide\"\n}\nsettings {\n    tab-transition-direction \"fixed\"\n    \
            tab-transition-timing \"snap\"\n}\n"
            .parse()
            .unwrap();
        let snapshot = snapshot_of(&doc);
        assert_eq!(snapshot.tab_transition, None);
        assert_eq!(snapshot.tab_timing.as_deref(), Some("glide"));
        assert_eq!(snapshot.tab_direction, None);
    }

    #[test]
    fn a_missing_file_snapshots_to_defaults_left_unset() {
        let store = Store {
            path: PathBuf::from(SETTINGS),
            doc: None,
            error: None,
            read_failed: false,
        };
        assert_eq!(store.snapshot(), Snapshot::default());
    }

    /// `Window::start`'s settings read: `snapshot()` against the six calls it made before
    /// (kept bench-only, so one run prints before and after) and an empty-loop baseline, on
    /// the file as written and stretched behind 500 filler children. Median of 21:
    ///
    /// ```sh
    /// cargo test --release -p avar startup_prefs_bench -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn startup_prefs_bench() {
        fn median_ns_per_iter(iters: u32, mut run: impl FnMut()) -> u128 {
            run();
            let mut samples = Vec::with_capacity(21);
            for _ in 0..21 {
                let at = std::time::Instant::now();
                for _ in 0..iters {
                    run();
                }
                samples.push(at.elapsed().as_nanos() / u128::from(iters));
            }
            samples.sort_unstable();
            samples[10]
        }
        fn store(text: &str) -> Store {
            Store {
                path: PathBuf::from(SETTINGS),
                doc: Some(text.parse().unwrap()),
                error: None,
                read_failed: false,
            }
        }
        fn old_switch(doc: Option<&KdlDocument>, setting: Setting) -> Option<bool> {
            actions_kdl::settings::read::<Setting>(doc)
                .0
                .into_iter()
                .find(|(saved, _)| *saved == setting)
                .map(|(_, on)| on)
        }
        fn old_choice(doc: Option<&KdlDocument>, name: &str) -> Option<String> {
            doc?.nodes()
                .iter()
                .find(|node| node.name().value() == "settings")?
                .children()?
                .nodes()
                .iter()
                .find(|node| node.name().value() == name)?
                .get(0)?
                .as_string()
                .map(str::to_owned)
        }
        fn old_six(prefs: &Store) -> Snapshot {
            let doc = prefs.doc();
            Snapshot {
                horizontal_tabs: old_switch(doc, Setting::HorizontalTabs),
                pane_headers: old_switch(doc, Setting::PaneHeaders),
                top_bar: old_switch(doc, Setting::TopBar),
                tab_transition: old_choice(doc, TAB_TRANSITION),
                tab_timing: old_choice(doc, TAB_TIMING),
                tab_direction: old_choice(doc, TAB_DIRECTION),
            }
        }
        const SIX_TEXT: &str = "    horizontal-tabs #true\n    pane-headers #false\n    \
            top-bar #true\n    tab-transition \"fade\"\n    tab-transition-timing \"glide\"\n    \
            tab-transition-direction \"fixed\"\n";
        let realistic = format!("settings {{\n{SIX_TEXT}}}\n");
        let mut stretched = String::from("settings {\n");
        for i in 0..500 {
            stretched.push_str(&format!("    filler-{i} \"x\"\n"));
        }
        stretched.push_str(SIX_TEXT);
        stretched.push_str("}\n");
        for (label, text, iters) in [
            ("realistic", realistic.as_str(), 10_000),
            ("stretched", stretched.as_str(), 1_000),
        ] {
            let prefs = store(text);
            assert_eq!(old_six(&prefs), prefs.snapshot());
            let baseline = median_ns_per_iter(iters, || {});
            let old_six_ns = median_ns_per_iter(iters, || {
                std::hint::black_box(old_six(&prefs));
            });
            let snapshot_ns = median_ns_per_iter(iters, || {
                std::hint::black_box(prefs.snapshot());
            });
            eprintln!(
                "startup_prefs_bench {label}: snapshot {snapshot_ns} ns/iter, \
                 old-six {old_six_ns} ns/iter, baseline {baseline} ns/iter \
                 (median of 21, {iters} iters/sample)"
            );
        }
    }
}
