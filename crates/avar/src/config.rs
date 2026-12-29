//! The two files Avar keeps: the keybind overrides and the settings. There is no settings system
//! behind them — a document is read once, one child is rewritten per change, and the rest of the
//! file survives.
use std::fs;
use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlNode};

/// Counts atomic writes in this process, so each temporary name is unique to its write:
/// two Avar windows must never share one temp file and rename each other's half-written text
/// into place.
static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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
        let path = dirs::config_dir()
            .map(|dir| dir.join("avar").join(file))
            .unwrap_or_else(|| PathBuf::from(file));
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
    /// failure for the editor's footer. A file that failed to read or parse is left alone: a
    /// fresh document would overwrite the user's broken file and hide the error.
    pub fn edit(&mut self, change: impl FnOnce(&mut KdlDocument)) {
        if self.doc.is_none() && self.error.is_some() {
            return;
        }
        let existed = self.doc.is_some();
        let mut doc = self.doc.take().unwrap_or_default();
        change(&mut doc);
        if !existed && doc.nodes().is_empty() {
            return;
        }
        self.doc = Some(doc);
        match self.write() {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(error),
        }
    }

    fn temporary_path(&self) -> PathBuf {
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "config".to_owned());
        let count = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.path
            .with_file_name(format!(".{name}.{}.{count}.tmp", std::process::id()))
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
        let temporary = self.temporary_path();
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
        let parsed: KdlDocument = text.parse().expect("a settings block is valid KDL");
        doc.nodes_mut().push(parsed.nodes()[0].clone());
        return;
    };
    if doc.nodes()[index].children().is_none() {
        let text = format!("settings {{\n    {body}\n}}\n");
        let parsed: KdlDocument = text.parse().expect("a settings block is valid KDL");
        doc.nodes_mut()[index] = parsed.nodes()[0].clone();
        return;
    }
    let node: KdlNode = body.parse().expect("a setting line is valid KDL");
    let children = doc.nodes_mut()[index]
        .children_mut()
        .as_mut()
        .expect("the settings node has children");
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
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no half-written temporary litters the config folder: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_write_gets_its_own_temporary_name() {
        let store = Store {
            path: PathBuf::from("/tmp/settings.kdl"),
            doc: None,
            error: None,
        };
        assert_ne!(store.temporary_path(), store.temporary_path());
    }

    #[test]
    fn an_unparseable_file_is_left_alone_and_keeps_its_error() {
        let dir =
            std::env::temp_dir().join(format!("avar-config-test-{}-malformed", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.kdl");
        let broken = "settings {\n    broken\n";
        fs::write(&path, broken).unwrap();
        let mut store = Store {
            path: path.clone(),
            doc: None,
            error: None,
        };
        store.read();
        assert!(
            store.error().is_some(),
            "the malformed file reports its error"
        );
        store.edit(|doc| write_setting(doc, TAB_TRANSITION, "fade"));
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        assert!(store.error().is_some(), "the error stays for the footer");
        assert!(
            store.doc().is_none(),
            "no fresh document replaces the broken one"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_no_op_edit_on_a_missing_file_creates_nothing() {
        let dir =
            std::env::temp_dir().join(format!("avar-config-test-{}-noop", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.kdl");
        let mut store = Store {
            path: path.clone(),
            doc: None,
            error: None,
        };
        store.edit(|doc| remove_setting(doc, TAB_TRANSITION));
        assert!(!path.exists(), "a no-op edit does not create an empty file");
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
}
