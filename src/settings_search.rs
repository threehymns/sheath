//! What the settings search can find, and how a query ranks it.
//!
//! The catalog is built from the same rows, rule sections and keybind actions the settings
//! pages draw, so a renamed label or a new action is searchable without a second list to
//! maintain. Keybind actions are secondary: a query that names one still offers matching
//! settings first. Ties keep catalog order, and keybind ties keep label order.

use std::collections::BTreeSet;

use actions::default_shortcut;
use rune::Shortcut;

use crate::app::SettingsTab;
use crate::keybinds::{Action, Keybinds};
use crate::material::Material;
use crate::rules::Rules;
use crate::settings::Setting;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsGroup {
    Browser,
    Window,
    Behavior,
    Columns,
}

impl SettingsGroup {
    pub const ALL: [SettingsGroup; 4] = [
        SettingsGroup::Browser,
        SettingsGroup::Window,
        SettingsGroup::Behavior,
        SettingsGroup::Columns,
    ];

    pub fn of(setting: Setting) -> SettingsGroup {
        match setting {
            Setting::ShowHidden
            | Setting::Inspector
            | Setting::GridLayout
            | Setting::ZebraStripes
            | Setting::ShowThumbnails
            | Setting::SystemIcons => SettingsGroup::Browser,
            Setting::FoldersFirst | Setting::ConfirmTrash | Setting::ConfirmDelete => {
                SettingsGroup::Behavior
            }
            Setting::ShowKind | Setting::ShowSize | Setting::ShowModified => SettingsGroup::Columns,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SettingsGroup::Browser => "Browser",
            SettingsGroup::Window => "Window",
            SettingsGroup::Behavior => "Behavior",
            SettingsGroup::Columns => "Columns",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SettingsGroup::Browser => "settings-browser",
            SettingsGroup::Window => "settings-window",
            SettingsGroup::Behavior => "settings-behavior",
            SettingsGroup::Columns => "settings-columns",
        }
    }
}

pub fn setting_label(setting: Setting) -> &'static str {
    match setting {
        Setting::ShowHidden => "Show hidden files",
        Setting::Inspector => "Show inspector",
        Setting::GridLayout => "Grid layout",
        Setting::ZebraStripes => "Zebra stripes",
        Setting::ShowThumbnails => "Show thumbnails",
        Setting::SystemIcons => "System icons",
        Setting::FoldersFirst => "Folders first",
        Setting::ConfirmTrash => "Confirm before trashing",
        Setting::ConfirmDelete => "Confirm before deleting",
        Setting::ShowKind => "Kind column",
        Setting::ShowSize => "Size column",
        Setting::ShowModified => "Date Modified column",
    }
}

pub fn setting_help(setting: Setting) -> Option<&'static str> {
    match setting {
        Setting::ShowHidden => {
            Some("Also list names that start with a dot, unless a folder rule says otherwise.")
        }
        Setting::Inspector => Some("The details and preview pane beside the table."),
        Setting::GridLayout => Some(
            "Show folders as tiles instead of a table of rows, unless a folder rule says otherwise.",
        ),
        Setting::ZebraStripes => Some("Alternate row backgrounds in the list layout."),
        Setting::ShowThumbnails => {
            Some("Show a small picture for each image, in the list and the grid.")
        }
        Setting::SystemIcons => Some("Use your desktop’s icons for folders and files."),
        Setting::FoldersFirst => Some("Keep folders above files in the list and the grid."),
        Setting::ConfirmTrash => Some("Ask before moving items to the Trash."),
        Setting::ConfirmDelete => {
            Some("Ask before deleting items for good, since the Trash cannot bring them back.")
        }
        Setting::ShowKind => Some("Show what each row is beside its name."),
        Setting::ShowSize => Some("Show each file's size in the list."),
        Setting::ShowModified => Some("Show when each row last changed."),
    }
}

fn setting_keywords(setting: Setting) -> &'static str {
    match setting {
        Setting::ShowHidden => "hidden dotfiles dots show hide toggle filter",
        Setting::Inspector => "inspector preview details pane information info",
        Setting::GridLayout => "grid tiles layout view icons",
        Setting::ZebraStripes => "zebra stripes alternating shading rows list",
        Setting::ShowThumbnails => "thumbnails previews pictures images photos",
        Setting::SystemIcons => "system desktop theme folder file",
        Setting::FoldersFirst => "folders first sort order directories",
        Setting::ConfirmTrash => "confirm trash bin recycle ask confirmation",
        Setting::ConfirmDelete => "confirm delete permanent destroy ask confirmation",
        Setting::ShowKind => "kind type column details",
        Setting::ShowSize => "size bytes column details",
        Setting::ShowModified => "modified date changed column details",
    }
}

/// A browser tab has no desktop icon theme, so that switch stays out of the web build.
pub fn available(setting: Setting) -> bool {
    available_on(setting, cfg!(target_arch = "wasm32"))
}

pub fn available_on(setting: Setting, web: bool) -> bool {
    !(web && setting == Setting::SystemIcons)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRow {
    Keybinds,
    Settings,
}

impl FileRow {
    pub fn label(self) -> &'static str {
        match self {
            FileRow::Keybinds => "Keybinds file",
            FileRow::Settings => "Settings file",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            FileRow::Keybinds => "keybinds",
            FileRow::Settings => "settings",
        }
    }
}

/// One page element a search result can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTarget {
    Setting(Setting),
    WindowMaterial,
    File(FileRow),
    FolderRules,
    EntryRules,
    Rule(usize),
    Keybind(Action),
}

impl SettingsTarget {
    pub fn tab(self) -> SettingsTab {
        match self {
            SettingsTarget::Setting(_)
            | SettingsTarget::WindowMaterial
            | SettingsTarget::File(_) => SettingsTab::General,
            SettingsTarget::FolderRules | SettingsTarget::EntryRules | SettingsTarget::Rule(_) => {
                SettingsTab::Rules
            }
            SettingsTarget::Keybind(_) => SettingsTab::Keybinds,
        }
    }

    /// Identifies the result row in the sidebar.
    pub fn id(self) -> String {
        match self {
            SettingsTarget::Setting(setting) => format!("setting-{}", setting.id()),
            SettingsTarget::WindowMaterial => "window-material".to_owned(),
            SettingsTarget::File(file) => format!("file-{}", file.id()),
            SettingsTarget::FolderRules => "folder-rules".to_owned(),
            SettingsTarget::EntryRules => "entry-rules".to_owned(),
            SettingsTarget::Rule(index) => format!("rule-{index}"),
            SettingsTarget::Keybind(action) => format!("keybind-{}", action.id()),
        }
    }

    pub fn row_key(self) -> String {
        format!("settings-result-{}", self.id())
    }

    /// The key of the element the page scrolls to. Empty when a rule no longer exists.
    pub fn dom_key(self, rules: &Rules) -> String {
        match self {
            SettingsTarget::Setting(setting) => {
                format!("settings-target-setting-{}", setting.id())
            }
            SettingsTarget::WindowMaterial => "settings-target-window-material".to_owned(),
            SettingsTarget::File(file) => format!("settings-target-file-{}", file.id()),
            SettingsTarget::FolderRules => "settings-folder-rules".to_owned(),
            SettingsTarget::EntryRules => "settings-entry-rules".to_owned(),
            SettingsTarget::Rule(index) => {
                crate::app::rule_key(&rules.rules, index).unwrap_or_default()
            }
            SettingsTarget::Keybind(action) => {
                format!("settings-target-keybind-{}", action.id())
            }
        }
    }

    /// The control that receives focus after the jump. Empty when the rule no longer exists.
    pub fn focus_key(self, rules: &Rules) -> String {
        match self {
            SettingsTarget::Setting(setting) => format!("setting-{}", setting.id()),
            SettingsTarget::WindowMaterial => "window-material".to_owned(),
            SettingsTarget::File(_) => self.dom_key(rules),
            SettingsTarget::FolderRules => "settings-folder-rules".to_owned(),
            SettingsTarget::EntryRules => "settings-entry-rules".to_owned(),
            SettingsTarget::Rule(_) => self.dom_key(rules),
            SettingsTarget::Keybind(action) => format!("record-{}-field", action.id()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSearchHit {
    pub target: SettingsTarget,
    pub title: String,
    pub section: String,
}

struct Entry {
    target: SettingsTarget,
    title: String,
    title_norm: String,
    section: String,
    fields: Vec<String>,
    secondary: bool,
    order: usize,
}

struct Catalog {
    entries: Vec<Entry>,
    next_order: usize,
}

impl Catalog {
    fn new() -> Catalog {
        Catalog {
            entries: Vec::new(),
            next_order: 0,
        }
    }

    fn push(
        &mut self,
        target: SettingsTarget,
        title: &str,
        section: &str,
        secondary: bool,
        add_fields: impl FnOnce(&mut Vec<String>),
    ) {
        let title_norm = normalize(title);
        let mut fields = Vec::new();
        push_field(&mut fields, title);
        push_field(&mut fields, section);
        if section.contains(" › ") {
            push_field(&mut fields, &section.replace(" › ", " "));
        }
        add_fields(&mut fields);
        self.entries.push(Entry {
            target,
            title: title.to_owned(),
            title_norm,
            section: section.to_owned(),
            fields,
            secondary,
            order: self.next_order,
        });
        self.next_order += 1;
    }
}

/// Search for a desktop window that can draw a material; the tests use this default.
#[cfg(test)]
pub fn search(query: &str, keybinds: &Keybinds, rules: &Rules) -> Vec<SettingsSearchHit> {
    search_on(
        query,
        keybinds,
        rules,
        cfg!(target_arch = "wasm32"),
        cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
        )) && !cfg!(feature = "hot"),
    )
}

pub fn search_on(
    query: &str,
    keybinds: &Keybinds,
    rules: &Rules,
    web: bool,
    material_supported: bool,
) -> Vec<SettingsSearchHit> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = query.split(' ').collect();
    let entries = catalog(keybinds, rules, web, material_supported);
    let mut matches: Vec<(u8, Entry)> = Vec::new();
    for entry in entries.entries {
        if !tokens
            .iter()
            .all(|token| entry.fields.iter().any(|field| field.contains(token)))
        {
            continue;
        }
        let rank = if entry.title_norm == query {
            5
        } else if entry.title_norm.starts_with(&query) {
            4
        } else if entry.title_norm.contains(&query) {
            3
        } else if tokens.iter().all(|token| entry.title_norm.contains(token)) {
            2
        } else if entry.fields.iter().any(|field| field.contains(&query)) {
            1
        } else {
            0
        };
        matches.push((rank, entry));
    }
    matches.sort_by(|(rank_a, a), (rank_b, b)| {
        a.secondary
            .cmp(&b.secondary)
            .then(rank_b.cmp(rank_a))
            .then(a.order.cmp(&b.order))
    });
    matches
        .into_iter()
        .map(|(_, entry)| SettingsSearchHit {
            target: entry.target,
            title: entry.title,
            section: entry.section,
        })
        .collect()
}

fn catalog(keybinds: &Keybinds, rules: &Rules, web: bool, material_supported: bool) -> Catalog {
    let mut catalog = Catalog::new();

    for &setting in Setting::ALL {
        if !available_on(setting, web) {
            continue;
        }
        let group = SettingsGroup::of(setting);
        let title = setting_label(setting);
        let section = format!("General › {}", group.label());
        catalog.push(
            SettingsTarget::Setting(setting),
            title,
            &section,
            false,
            |fields| {
                push_field(fields, "General");
                push_field(fields, group.label());
                push_field(fields, setting.name());
                push_field(fields, setting.id());
                push_field(fields, setting_keywords(setting));
                if let Some(help) = setting_help(setting) {
                    push_field(fields, help);
                }
                push_field(fields, "settings setting");
            },
        );
    }

    if material_supported && !web {
        catalog.push(
            SettingsTarget::WindowMaterial,
            "Window material",
            "General › Window",
            false,
            |fields| {
                push_field(fields, "General");
                push_field(fields, "Window");
                push_field(fields, Material::FILE_NAME);
                push_field(fields, Material::HELP);
                push_field(
                    fields,
                    "backdrop blur transparency translucent mica acrylic vibrancy glass see through",
                );
                push_field(fields, "settings setting");
            },
        );
    }

    catalog.push(
        SettingsTarget::File(FileRow::Keybinds),
        FileRow::Keybinds.label(),
        "General › Files",
        false,
        |fields| {
            push_field(fields, "General");
            push_field(fields, "Files");
            push_field(fields, "Keybinds");
            push_field(
                fields,
                "keybinds.kdl keybindings keybinding shortcuts shortcut keys kdl copy path saved where",
            );
        },
    );
    catalog.push(
        SettingsTarget::File(FileRow::Settings),
        FileRow::Settings.label(),
        "General › Files",
        false,
        |fields| {
            push_field(fields, "General");
            push_field(fields, "Files");
            push_field(fields, "Settings");
            push_field(
                fields,
                "config.kdl configuration config options preferences kdl copy path saved where",
            );
        },
    );

    catalog.push(
        SettingsTarget::FolderRules,
        "Folder rules",
        "Rules",
        false,
        |fields| {
            push_field(fields, "Rules");
            push_field(fields, "Folder");
            push_field(fields, "folder-rule");
            push_field(
                fields,
                "folder rules layout sort direction show-hidden hidden grid list min-items \
                 max-items path match exclude inherit add rule config.kdl rules",
            );
            push_field(fields, "Folder rules folder rule");
        },
    );
    catalog.push(
        SettingsTarget::EntryRules,
        "Entry rules",
        "Rules",
        false,
        |fields| {
            push_field(fields, "Rules");
            push_field(fields, "Entry");
            push_field(fields, "entry-rule");
            push_field(
                fields,
                "entry rules show hide pin name kind extension path match exclude inherit \
                 add rule config.kdl rules entries",
            );
            push_field(fields, "Entry rules entry rule");
        },
    );

    for (index, rule) in rules.rules.iter().enumerate() {
        let title = rule.summary();
        let section = format!("Rules › {} rules", rule.kind_label());
        catalog.push(
            SettingsTarget::Rule(index),
            &title,
            &section,
            false,
            |fields| {
                push_field(fields, "Rules");
                push_field(fields, rule.kind_label());
                push_field(fields, rule.kind.node());
                push_field(fields, &rule.details());
                if let Some(name) = &rule.name {
                    push_field(fields, name);
                }
                push_field(
                    fields,
                    "rule rules config.kdl match exclude inherit properties",
                );
            },
        );
    }

    let mut actions: Vec<Action> = Action::ALL.to_vec();
    actions.sort_by_key(|action| action.label().trim_end_matches('…').to_lowercase());
    for action in actions {
        let title = action.label();
        catalog.push(
            SettingsTarget::Keybind(action),
            title,
            "Keybinds",
            true,
            |fields| {
                push_field(fields, "Keybinds");
                push_field(fields, "Shortcuts");
                push_field(fields, "keyboard shortcuts");
                push_field(
                    fields,
                    "keybindings keybinding keybinds shortcuts shortcut keys key hotkeys bindings",
                );
                push_field(fields, action.id());
                push_field(fields, &action.id().replace('-', " "));
                if let Some(chord) = keybinds.chord(action) {
                    add_chord_fields(fields, chord);
                }
                if let Some(chord) = default_shortcut(action) {
                    add_chord_fields(fields, &chord);
                }
            },
        );
    }

    catalog
}

fn add_chord_fields(fields: &mut Vec<String>, chord: &Shortcut) {
    let base = chord.to_string();
    let parts: Vec<&str> = base.split('+').collect();
    let mut variants = BTreeSet::new();
    variants.insert(base.clone());
    for part in &parts {
        let replacements: &[&str] = match *part {
            "super" => &["cmd", "command", "mod", "win", "meta"],
            "ctrl" => &["control", "mod"],
            _ => &[],
        };
        for replacement in replacements {
            let replaced = parts
                .iter()
                .map(|piece| if piece == part { *replacement } else { *piece })
                .collect::<Vec<_>>()
                .join("+");
            variants.insert(replaced);
        }
    }
    for variant in variants {
        push_field(fields, &variant);
    }
    let keycaps = chord.menu_keycaps();
    if !keycaps.is_empty() {
        push_field(fields, &keycaps.join("+"));
        push_field(fields, &keycaps.join(" "));
    }
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn push_field(fields: &mut Vec<String>, text: &str) {
    let normalized = normalize(text);
    if !normalized.is_empty() {
        fields.push(normalized);
    }
}
