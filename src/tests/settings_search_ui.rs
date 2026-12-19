use super::helpers::*;
use crate::app::{App, SettingsTab};
use crate::keybinds::Action;
use crate::settings::Setting;
use crate::settings_search::SettingsTarget;
use rune::accesskit::{Node, Role, TreeUpdate};
use rune::{Key, KeyEvent, Mods, Runtime};
use std::fs;

fn open_settings(rt: &mut Runtime<App>) {
    rt.frame(0.0);
    click(rt, "open-settings");
}

fn key(rt: &mut Runtime<App>, event: KeyEvent) {
    rt.key(event);
    rt.frame(0.1);
}

fn plain(event: Key) -> KeyEvent {
    KeyEvent {
        key: event,
        mods: Mods::default(),
    }
}

fn type_text(rt: &mut Runtime<App>, text: &str) {
    key(
        rt,
        KeyEvent {
            key: Key::Text(text.into()),
            mods: Mods::default(),
        },
    );
}

fn find_shortcut(rt: &mut Runtime<App>) {
    key(
        rt,
        KeyEvent {
            key: Key::Command('f'),
            mods: command(),
        },
    );
}

fn settle(rt: &mut Runtime<App>, frames: usize) {
    for _ in 0..frames {
        rt.frame(0.04);
    }
}

fn focused_key(rt: &Runtime<App>) -> Option<String> {
    let tree = rt.accessibility_tree();
    tree.nodes.iter().find_map(|(id, node)| {
        (*id == tree.focus)
            .then(|| node.author_id().map(str::to_owned))
            .flatten()
    })
}

fn focused_label(rt: &Runtime<App>) -> Option<String> {
    let tree = rt.accessibility_tree();
    tree.nodes.iter().find_map(|(id, node)| {
        (*id == tree.focus)
            .then(|| node.label().map(str::to_owned))
            .flatten()
    })
}

fn node<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

fn inside(rt: &Runtime<App>, key: &str, scope: &str) -> bool {
    let Some((rect, _)) = rt.presented(key) else {
        return false;
    };
    let Some((panel, _)) = rt.presented(scope) else {
        return false;
    };
    rect[1] + 0.5 >= panel[1] && rect[1] + rect[3] <= panel[1] + panel[3] + 0.5
}

#[test]
fn search_sits_atop_the_rail_and_replaces_tabs_with_results() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    let (search, _) = rt.presented("settings-search").expect("search field is up");
    let (first_tab, _) = rt.presented("settings-tab-general").expect("tabs are up");
    assert!(
        search[1] + search[3] <= first_tab[1],
        "search sits above the tabs"
    );
    assert!(
        rt.find("settings-search-shortcut").is_some(),
        "empty field shows / hint"
    );
    assert!(rt.find("settings-version").is_some());
    assert!(rt.find("settings-search-empty").is_none());

    find_shortcut(&mut rt);
    assert!(rt.state.settings_search.query.focused);
    type_text(&mut rt, "grid");
    assert_eq!(rt.state.settings_search.query_text(), "grid");
    assert!(
        rt.find("settings-tab-general").is_none(),
        "results replace tabs"
    );
    assert!(rt.find("settings-search-shortcut").is_none());
    assert!(rt.find("settings-search-clear").is_some());
    assert!(
        rt.find("settings-version").is_some(),
        "version stays at the foot"
    );
    assert!(rt.find("settings-search-list").is_some());
    assert!(rt.find("settings-result-setting-grid").is_some());

    let tree = rt.accessibility_tree();
    let input = tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.label() == Some("Search settings")).then_some(node))
        .expect("the field is named Search settings");
    assert!(matches!(input.role(), Role::TextInput | Role::SearchInput));
    let list = node(&tree, "settings-search-list");
    assert_eq!(list.role(), Role::ListBox);
    let result = node(&tree, "settings-result-setting-grid");
    assert_eq!(result.role(), Role::ListBoxOption);
    assert_eq!(result.label(), Some("Grid layout, General › Browser"));
    assert_eq!(result.is_selected(), Some(true));
}

#[test]
fn slash_and_find_focus_the_field_without_stealing_from_text_fields() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    click(&mut rt, "settings-tab-keybinds");
    assert_eq!(rt.state.settings, Some(SettingsTab::Keybinds));
    key(&mut rt, plain(Key::Text("/".into())));
    assert!(
        rt.state.settings_search.query.focused,
        "/ focuses the field"
    );
    assert!(
        rt.state.settings_search.query.text.is_empty(),
        "the slash focused the field instead of becoming its text"
    );

    // In another text field, / is text and must not jump to the settings search.
    let rule_dir = fixture();
    fs::write(
        rule_dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&rule_dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    click(&mut rt, "rule-field-name");
    type_text(&mut rt, "/");
    assert!(
        rt.state.settings_search.query.text.is_empty(),
        "a text field keeps its slash"
    );
    assert!(!rt.state.settings_search.query.focused);
    let name = &rt.state.rule_edit.as_ref().unwrap().fields["name"].text;
    assert_eq!(name, "here/", "the slash reached the rule field");

    find_shortcut(&mut rt);
    assert!(
        rt.state.settings_search.query.focused,
        "Cmd/Ctrl+F works over a text field"
    );
}

#[test]
fn escape_clears_before_closing_and_blank_queries_show_tabs() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "grid");
    assert!(rt.find("settings-search-list").is_some());
    key(&mut rt, plain(Key::Escape));
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::General),
        "first Escape stays"
    );
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(rt.find("settings-tab-general").is_some(), "tabs are back");
    assert!(rt.find("settings-search-list").is_none());
    assert!(
        rt.state.settings_search.query.focused,
        "field keeps the keyboard"
    );

    key(&mut rt, plain(Key::Escape));
    assert!(rt.state.settings.is_none(), "empty Escape closes settings");

    open_settings(&mut rt);
    assert!(
        rt.state.settings_search.query.text.is_empty(),
        "reopen starts clean"
    );
    find_shortcut(&mut rt);
    type_text(&mut rt, "   ");
    assert_eq!(rt.state.settings_search.query.text, "   ");
    assert!(rt.find("settings-tab-general").is_some());
    assert!(rt.find("settings-search-list").is_none());
    assert!(rt.find("settings-search-empty").is_none());
    key(&mut rt, plain(Key::Escape));
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert!(rt.state.settings_search.query.text.is_empty());

    type_text(&mut rt, "zzzz");
    assert!(rt.find("settings-search-empty").is_some());
    let tree = rt.accessibility_tree();
    let empty = node(&tree, "settings-search-empty");
    assert_eq!(empty.role(), Role::Status);
    assert_eq!(empty.label(), Some("No settings found"));
    let selected_before = rt.state.settings_search.selected;
    key(&mut rt, plain(Key::Down));
    key(&mut rt, plain(Key::Enter));
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert_eq!(rt.state.settings_search.query_text(), "zzzz");
    assert_eq!(rt.state.settings_search.selected, selected_before);
}

#[test]
fn arrows_wrap_scroll_and_enter_opens_the_active_result() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "s");
    let hits = rt.state.settings_search_hits();
    assert!(
        hits.len() > 12,
        "a broad query lists more than fits: {}",
        hits.len()
    );
    let last_key = hits.last().unwrap().target.row_key();

    key(&mut rt, plain(Key::Up));
    assert_eq!(
        rt.state.settings_search.selected,
        hits.len() - 1,
        "Up wraps to last"
    );
    settle(&mut rt, 25);
    assert!(
        inside(&rt, &last_key, "settings-search-scroll"),
        "active row is scrolled into view"
    );

    key(&mut rt, plain(Key::Down));
    assert_eq!(rt.state.settings_search.selected, 0, "Down wraps to first");
    key(&mut rt, plain(Key::Down));
    assert_eq!(rt.state.settings_search.selected, 1);
    key(&mut rt, plain(Key::Up));
    assert_eq!(rt.state.settings_search.selected, 0);

    key(&mut rt, plain(Key::Escape));
    type_text(&mut rt, "grid");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert_eq!(
        rt.state.settings_search.query_text(),
        "grid",
        "query is kept"
    );
    assert!(rt.find("settings-search-list").is_some(), "results stay up");
    assert_eq!(focused_key(&rt).as_deref(), Some("setting-grid"));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Setting(Setting::GridLayout))
            .is_some(),
        "the opened target pulses"
    );
    settle(&mut rt, 40);
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Setting(Setting::GridLayout))
            .is_none(),
        "the pulse ends"
    );
}

#[test]
fn choosing_a_deep_setting_scrolls_focuses_and_highlights_its_row() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);
    find_shortcut(&mut rt);
    type_text(&mut rt, "date modified");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings_search.query_text(), "date modified");
    assert!(rt.find("settings-search-list").is_some());
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    let target = SettingsTarget::Setting(Setting::ShowModified);
    let focus = target.focus_key(&rt.state.rules);
    let row = target.dom_key(&rt.state.rules);
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some(focus.as_str()),
        "the switch takes focus"
    );
    assert!(
        rt.state.settings_scroll_offset() > 1.0,
        "the page scrolled down to reach the row"
    );
    assert!(inside(&rt, &row, "settings-scroll"));
    assert!(rt.state.settings_search.pulse(target).is_some());

    key(&mut rt, plain(Key::Escape));
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::General),
        "Escape clears the kept query instead of closing settings"
    );
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(rt.state.settings_search.query.focused);
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "Escape with a query clears it and gives the field focus"
    );
}

#[test]
fn files_keybind_and_rule_results_open_their_rows() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"projects\" {\n    match path=\"~/Projects/**\"\n    layout grid\n}\n\n\
         entry-rule \"notes\" {\n    match path=\"~/.config/notes\"\n    hidden #false\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "settings file");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert_eq!(rt.state.settings_search.query_text(), "settings file");
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("settings-target-file-settings"),
        "the Files row takes focus"
    );
    assert!(inside(
        &rt,
        "settings-target-file-settings",
        "settings-scroll"
    ));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::File(
                crate::settings_search::FileRow::Settings
            ))
            .is_some()
    );

    key(&mut rt, plain(Key::Escape));
    type_text(&mut rt, "rename");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::Keybinds));
    assert_eq!(rt.state.settings_search.query_text(), "rename");
    assert!(rt.find("settings-search-list").is_some());
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("record-rename-field"),
        "the recorder field takes focus"
    );
    assert!(inside(
        &rt,
        "settings-target-keybind-rename",
        "settings-scroll"
    ));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Keybind(Action::Rename))
            .is_some()
    );

    key(&mut rt, plain(Key::Escape));
    type_text(&mut rt, "notes");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(rt.state.settings_search.query_text(), "notes");
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("rule-notes-0"),
        "the matching rule row takes focus"
    );
    assert!(inside(&rt, "rule-notes-0", "settings-scroll"));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(1))
            .is_some()
    );

    key(&mut rt, plain(Key::Escape));
    type_text(&mut rt, "folder rules");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("settings-folder-rules"),
        "the section takes focus"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::FolderRules)
            .is_some()
    );
}

#[test]
fn a_clicked_result_keeps_the_query_and_the_clear_button_refocuses_the_field() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);
    find_shortcut(&mut rt);
    type_text(&mut rt, "grid");

    click(&mut rt, "settings-result-setting-grid");
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert_eq!(
        rt.state.settings_search.query_text(),
        "grid",
        "a click keeps the query"
    );
    assert!(rt.find("settings-search-list").is_some());
    assert_eq!(focused_key(&rt).as_deref(), Some("setting-grid"));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Setting(Setting::GridLayout))
            .is_some()
    );

    click(&mut rt, "settings-search-clear");
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(rt.find("settings-tab-general").is_some());
    assert!(
        rt.state.settings_search.query.focused,
        "clearing returns the caret"
    );
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "the search field holds focus after Clear"
    );
}

#[test]
fn a_dirty_rule_draft_refuses_search_jumps_to_another_tab() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/edited".to_owned();
    rt.state.apply_rule_fields();
    assert!(rt.state.rule_edit_dirty());

    find_shortcut(&mut rt);
    assert!(rt.state.settings_search.query.focused);
    type_text(&mut rt, "grid layout");
    key(&mut rt, plain(Key::Enter));
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::Rules),
        "Enter refuses another tab while the draft is dirty"
    );
    assert!(rt.state.rule_edit_dirty(), "the draft survives");
    assert_eq!(rt.state.settings_search.query_text(), "grid layout");
    assert!(rt.find("settings-search-list").is_some(), "results stay up");

    click(&mut rt, "settings-result-setting-grid");
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::Rules),
        "a click refuses the same way"
    );
    assert!(rt.state.rule_edit_dirty());
    assert_eq!(rt.state.settings_search.query_text(), "grid layout");

    key(&mut rt, plain(Key::Escape));
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(
        rt.state.rule_edit_dirty(),
        "clearing the query leaves the draft"
    );
    key(&mut rt, plain(Key::Escape));
    assert!(
        rt.state.rule_edit.is_none(),
        "the next Escape discards the form as before"
    );
    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    key(&mut rt, plain(Key::Escape));
    assert!(
        rt.state.settings.is_none(),
        "empty Escape closes the settings"
    );
}

#[test]
fn a_dirty_rule_draft_survives_same_tab_jumps_and_escape() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/edited".to_owned();
    rt.state.apply_rule_fields();
    assert!(rt.state.rule_edit_dirty());

    find_shortcut(&mut rt);
    type_text(&mut rt, "folder rules");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("settings-folder-rules"),
        "a same-tab jump lands on its target"
    );
    assert!(rt.state.rule_edit_dirty());
    key(&mut rt, plain(Key::Escape));
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(
        rt.state.rule_edit_dirty(),
        "Escape clears the query before touching the draft"
    );

    type_text(&mut rt, "here");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert!(
        inside(&rt, "rule-editor-0", "settings-scroll"),
        "a rule jump lands on its open editor"
    );
    assert!(rt.state.rule_edit_dirty());
    key(&mut rt, plain(Key::Escape));
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(rt.state.rule_edit_dirty());
}
