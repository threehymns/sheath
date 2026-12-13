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

pub struct Store {
    path: PathBuf,
    /// The file as last read or written. `None` until something edits it, so an app that never
    /// records a shortcut never creates the file.
    doc: Option<KdlDocument>,
    error: Option<String>,
}

impl Store {
    /// Opens one file of the app's config folder, which reads as absent the first time.
    pub fn open(file: &str) -> Store {
        let path = config_path(file);
        let mut store = Store {
            path,
            doc: None,
            error: None,
        };
        store.read();
        store
    }

    fn read(&mut self) {
        match fs::read_to_string(&self.path) {
            Ok(text) => match text.parse::<KdlDocument>() {
                Ok(doc) => self.doc = Some(doc),
                Err(error) => self.error = Some(error.to_string()),
            },
            // No file yet is the normal first run, not an error to show.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.error = Some(error.to_string()),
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

    /// A setting the file names, or `None` for one it leaves at its default.
    pub fn setting(&self, setting: Setting) -> Option<bool> {
        actions_kdl::settings::read::<Setting>(self.doc())
            .into_iter()
            .find(|(saved, _)| *saved == setting)
            .map(|(_, on)| on)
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

    /// A choice the file names, such as `tab-transition "fade"`, or `None` when it leaves the
    /// setting at its default.
    pub fn choice(&self, name: &str) -> Option<String> {
        choice_in(self.doc()?, name)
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
            Ok(()) => self.error = None,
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
        store.edit(|doc| write_appearance(doc, appearance));
    }
}

/// The value of one string setting in a parsed document.
fn choice_in(doc: &KdlDocument, name: &str) -> Option<String> {
    doc.nodes()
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

    #[test]
    fn a_choice_writes_reads_and_removes_beside_the_switches() {
        let mut doc: KdlDocument = "settings {\n    // keep me\n    pane-headers #true\n}\n"
            .parse()
            .unwrap();
        write_setting(&mut doc, TAB_TRANSITION, "fade");
        write_setting(&mut doc, TAB_TIMING, "spring");
        assert_eq!(choice_in(&doc, TAB_TRANSITION).as_deref(), Some("fade"));
        assert_eq!(choice_in(&doc, TAB_TIMING).as_deref(), Some("spring"));
        assert_eq!(choice_in(&doc, "pane-headers"), None);

        remove_setting(&mut doc, TAB_TRANSITION);
        assert_eq!(choice_in(&doc, TAB_TRANSITION), None);
        assert_eq!(choice_in(&doc, TAB_TIMING).as_deref(), Some("spring"));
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

    #[test]
    fn a_choice_makes_the_settings_block_when_the_file_has_none() {
        let mut doc: KdlDocument = "keybinds {\n    new-tab \"ctrl+t\"\n}\n".parse().unwrap();
        write_setting(&mut doc, TAB_TRANSITION, "slide-vertical");
        assert_eq!(
            choice_in(&doc, TAB_TRANSITION).as_deref(),
            Some("slide-vertical")
        );
        assert!(doc.to_string().contains("keybinds"));
    }

    /// What `Window::start` pays to read the settings file before a snapshot exists: the six
    /// calls (three switches, three choices) against an empty-loop baseline, on the file as
    /// written and on the same file stretched with filler the reads must walk past. Manual
    /// benchmark, median of 21 samples:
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
            }
        }
        const SIX: &str = "    horizontal-tabs #true\n    pane-headers #false\n    \
            top-bar #true\n    tab-transition \"fade\"\n    tab-transition-timing \"glide\"\n    \
            tab-transition-direction \"fixed\"\n";
        let realistic = format!("settings {{\n{SIX}}}\n");
        let mut stretched = String::from("settings {\n");
        for i in 0..500 {
            stretched.push_str(&format!("    filler-{i} \"x\"\n"));
        }
        stretched.push_str(SIX);
        stretched.push_str("}\n");
        for (label, text, iters) in [
            ("realistic", realistic.as_str(), 10_000),
            ("stretched", stretched.as_str(), 1_000),
        ] {
            let prefs = store(text);
            assert_eq!(prefs.setting(Setting::HorizontalTabs), Some(true));
            assert_eq!(prefs.setting(Setting::PaneHeaders), Some(false));
            assert_eq!(prefs.setting(Setting::TopBar), Some(true));
            assert_eq!(prefs.choice(TAB_TRANSITION).as_deref(), Some("fade"));
            assert_eq!(prefs.choice(TAB_TIMING).as_deref(), Some("glide"));
            assert_eq!(prefs.choice(TAB_DIRECTION).as_deref(), Some("fixed"));
            let baseline = median_ns_per_iter(iters, || {});
            let old_six = median_ns_per_iter(iters, || {
                std::hint::black_box((
                    prefs.setting(Setting::HorizontalTabs),
                    prefs.setting(Setting::PaneHeaders),
                    prefs.setting(Setting::TopBar),
                    prefs.choice(TAB_TRANSITION),
                    prefs.choice(TAB_TIMING),
                    prefs.choice(TAB_DIRECTION),
                ));
            });
            eprintln!(
                "startup_prefs_bench {label}: old-six {old_six} ns/iter, \
                 baseline {baseline} ns/iter (median of 21, {iters} iters/sample)"
            );
        }
    }
}
