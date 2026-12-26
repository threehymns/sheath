use super::helpers::*;
use crate::app::{App, SettingsTab};
use crate::keybinds::{Action, Keybinds};
use crate::settings::Setting;
use crate::settings_search::{
    self, FileRow, SettingsSearchHit, SettingsTarget, available, available_on,
};
use std::fs;

fn hits(query: &str, app: &App) -> Vec<SettingsSearchHit> {
    settings_search::search(query, &app.keybinds, &app.rules)
}

fn targets(query: &str, app: &App) -> Vec<SettingsTarget> {
    hits(query, app).into_iter().map(|hit| hit.target).collect()
}

fn configured_app(dir: &tempfile::TempDir) -> App {
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"projects\" {\n    match path=\"~/Projects/**\"\n    layout grid\n    sort modified\n}\n\n\
         entry-rule \"notes\" {\n    match path=\"~/.config/notes\"\n    hidden #false\n}\n",
    )
    .unwrap();
    app_in_config_dir(dir).0
}

#[test]
fn a_query_finds_settings_by_title_help_name_group_and_section() {
    let dir = fixture();
    let app = configured_app(&dir);

    let found = hits("show hidden files", &app);
    assert_eq!(
        found[0].target,
        SettingsTarget::Setting(Setting::ShowHidden)
    );
    assert_eq!(found[0].title, "Show hidden files");
    assert_eq!(found[0].section, "General › Browser");

    assert_eq!(
        targets("details and preview", &app)[0],
        SettingsTarget::Setting(Setting::Inspector),
        "help text is searchable"
    );
    assert_eq!(
        targets("show-hidden", &app)[0],
        SettingsTarget::Setting(Setting::ShowHidden),
        "the KDL setting name is searchable"
    );
    let columns = targets("Columns", &app);
    for setting in [Setting::ShowKind, Setting::ShowSize, Setting::ShowModified] {
        assert!(
            columns.contains(&SettingsTarget::Setting(setting)),
            "group label finds {setting:?}"
        );
    }
    assert_eq!(
        targets("  SHOW   Hidden ", &app)[0],
        SettingsTarget::Setting(Setting::ShowHidden),
        "case and runs of whitespace are normalised"
    );
}

#[test]
fn ranking_puts_title_matches_above_field_matches_and_secondary_items_last() {
    let dir = fixture();
    let app = configured_app(&dir);

    let found = hits("grid layout", &app);
    assert_eq!(
        found[0].target,
        SettingsTarget::Setting(Setting::GridLayout),
        "an exact title ranks first"
    );
    assert!(
        found
            .iter()
            .any(|hit| hit.target == SettingsTarget::Keybind(Action::ToggleLayout)),
        "the keybind with the words in its label is still found"
    );

    let hidden = targets("hidden", &app);
    assert_eq!(
        hidden[0],
        SettingsTarget::Setting(Setting::ShowHidden),
        "a title match beats field-only matches"
    );
    let keybind_at = hidden
        .iter()
        .position(|target| *target == SettingsTarget::Keybind(Action::ToggleHidden))
        .expect("the keybind is found by its label");
    let primary_count = hidden
        .iter()
        .filter(|target| !matches!(target, SettingsTarget::Keybind(_)))
        .count();
    assert!(
        keybind_at >= primary_count,
        "secondary keybinds sort after every primary match"
    );

    let settings = hits("settings", &app);
    assert_eq!(
        settings[0].target,
        SettingsTarget::File(FileRow::Settings),
        "the title prefix beats a keybind's exact title"
    );
    assert_eq!(
        settings.last().unwrap().target,
        SettingsTarget::Keybind(Action::OpenSettings),
        "the exact keybind title is still secondary"
    );
}

#[test]
fn every_token_must_match_some_field() {
    let dir = fixture();
    let app = configured_app(&dir);

    assert!(
        targets("browser thumbnails", &app)
            .contains(&SettingsTarget::Setting(Setting::ShowThumbnails))
    );
    assert!(targets("general files", &app).contains(&SettingsTarget::File(FileRow::Keybinds)));
    assert!(targets("general files", &app).contains(&SettingsTarget::File(FileRow::Settings)));
    assert!(
        targets("behavior confirm trash", &app)
            .contains(&SettingsTarget::Setting(Setting::ConfirmTrash))
    );
    assert!(
        targets("inspector details preview", &app)
            .contains(&SettingsTarget::Setting(Setting::Inspector))
    );
    assert!(
        targets("grid zzz", &app).is_empty(),
        "a token no field holds excludes the entry"
    );
    assert!(
        targets("   ", &app).is_empty(),
        "a blank query lists nothing"
    );
}

#[test]
fn files_sections_and_configured_rules_are_in_the_catalog() {
    let dir = fixture();
    let app = configured_app(&dir);

    assert_eq!(
        targets("keybinds file", &app)[0],
        SettingsTarget::File(FileRow::Keybinds)
    );
    assert_eq!(
        targets("settings file", &app)[0],
        SettingsTarget::File(FileRow::Settings)
    );
    assert_eq!(
        targets("keybinds.kdl", &app)[0],
        SettingsTarget::File(FileRow::Keybinds)
    );
    assert_eq!(
        targets("config.kdl", &app)[0],
        SettingsTarget::File(FileRow::Settings)
    );
    assert_eq!(
        targets("config", &app)[0],
        SettingsTarget::File(FileRow::Settings),
        "a generic config query puts the settings file above unrelated settings"
    );
    assert!(
        targets("preferences", &app)
            .iter()
            .all(|target| *target == SettingsTarget::File(FileRow::Settings)),
        "generic words do not tie every setting in catalog order"
    );

    let folder = hits("folder rules", &app);
    assert_eq!(folder[0].target, SettingsTarget::FolderRules);
    assert!(
        folder
            .iter()
            .any(|hit| hit.target == SettingsTarget::Rule(0)),
        "the configured folder rule matches through its section"
    );
    assert_eq!(targets("entry rules", &app)[0], SettingsTarget::EntryRules);
    assert_eq!(targets("projects", &app)[0], SettingsTarget::Rule(0));
    assert_eq!(targets("notes", &app)[0], SettingsTarget::Rule(1));

    let rule = hits("projects", &app);
    assert_eq!(rule[0].section, "Rules › Folder rules");
    let all_rules = hits("folder-rule", &app);
    assert!(
        all_rules
            .iter()
            .any(|hit| hit.target == SettingsTarget::FolderRules)
    );
    assert!(
        all_rules
            .iter()
            .any(|hit| hit.target == SettingsTarget::Rule(0))
    );
}

#[test]
fn keybinds_are_found_by_label_id_and_current_or_default_chord() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);

    assert_eq!(
        targets("rename", &app)[0],
        SettingsTarget::Keybind(Action::Rename)
    );
    assert_eq!(
        targets("open-settings", &app)[0],
        SettingsTarget::Keybind(Action::OpenSettings)
    );
    let toggle = targets("toggle layout", &app);
    assert!(toggle.contains(&SettingsTarget::Keybind(Action::ToggleLayout)));

    let default_chord = app
        .keybinds
        .chord(Action::OpenSettings)
        .expect("Settings has a default chord")
        .to_string();
    assert_eq!(
        targets(&default_chord, &app)[0],
        SettingsTarget::Keybind(Action::OpenSettings)
    );
    assert_eq!(
        targets("mod+comma", &app)[0],
        SettingsTarget::Keybind(Action::OpenSettings),
        "the primary modifier is also searchable as mod"
    );

    let mut keybinds = Keybinds::defaults();
    keybinds
        .set(Action::Rename, Some(&"ctrl+alt+r".parse().unwrap()))
        .unwrap();
    let custom = settings_search::search("ctrl+alt+r", &keybinds, &app.rules);
    assert_eq!(custom[0].target, SettingsTarget::Keybind(Action::Rename));
    let old = settings_search::search("f2", &keybinds, &app.rules);
    assert_eq!(
        old[0].target,
        SettingsTarget::Keybind(Action::Rename),
        "the default chord stays searchable after a custom binding"
    );
    let words = settings_search::search("keyboard terminal", &keybinds, &app.rules);
    assert!(
        words
            .iter()
            .any(|hit| hit.target == SettingsTarget::Keybind(Action::OpenTerminal))
    );
    let id_words = settings_search::search("keybinding open-terminal", &keybinds, &app.rules);
    assert!(
        id_words
            .iter()
            .any(|hit| hit.target == SettingsTarget::Keybind(Action::OpenTerminal))
    );
}

#[test]
fn system_icons_is_left_out_of_web_search_only() {
    let keybinds = Keybinds::defaults();
    let rules = crate::rules::Rules::default();
    let web = settings_search::search_on("system icons", &keybinds, &rules, true, false);
    assert!(
        !web.iter()
            .any(|hit| hit.target == SettingsTarget::Setting(Setting::SystemIcons)),
        "the web build has no System icons switch to open"
    );
    let desktop = settings_search::search_on("system icons", &keybinds, &rules, false, false);
    assert_eq!(
        desktop[0].target,
        SettingsTarget::Setting(Setting::SystemIcons)
    );
    assert!(!available_on(Setting::SystemIcons, true));
    assert!(available_on(Setting::SystemIcons, false));
    assert!(available(Setting::ShowHidden));
}

#[test]
fn targets_know_their_tab_and_page_keys() {
    let dir = fixture();
    let app = configured_app(&dir);
    let setting = SettingsTarget::Setting(Setting::GridLayout);
    assert_eq!(setting.tab(), SettingsTab::General);
    assert_eq!(setting.row_key(), "settings-result-setting-grid");
    assert_eq!(setting.dom_key(&app.rules), "settings-target-setting-grid");
    assert_eq!(setting.focus_key(&app.rules), "setting-grid");

    let file = SettingsTarget::File(FileRow::Settings);
    assert_eq!(file.tab(), SettingsTab::General);
    assert_eq!(file.dom_key(&app.rules), "settings-target-file-settings");
    assert_eq!(file.focus_key(&app.rules), "settings-target-file-settings");

    assert_eq!(SettingsTarget::FolderRules.tab(), SettingsTab::Rules);
    assert_eq!(
        SettingsTarget::FolderRules.dom_key(&app.rules),
        "settings-folder-rules"
    );
    let rule = SettingsTarget::Rule(0);
    assert_eq!(rule.tab(), SettingsTab::Rules);
    assert_eq!(rule.dom_key(&app.rules), "rule-projects-0");
    assert_eq!(rule.focus_key(&app.rules), "rule-projects-0");
    assert_eq!(
        SettingsTarget::Rule(9).dom_key(&app.rules),
        "",
        "a removed rule has no page element"
    );

    let keybind = SettingsTarget::Keybind(Action::Rename);
    assert_eq!(keybind.tab(), SettingsTab::Keybinds);
    assert_eq!(
        keybind.dom_key(&app.rules),
        "settings-target-keybind-rename"
    );
    assert_eq!(keybind.focus_key(&app.rules), "record-rename-field");
}
