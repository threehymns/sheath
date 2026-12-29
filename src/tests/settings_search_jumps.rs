use super::helpers::*;
use crate::app::SettingsTab;
use crate::settings::Setting;
use crate::settings_search::SettingsTarget;
use rune::{Key, KeyEvent, Mods};
use std::fs;

#[test]
fn escape_clears_the_query_and_cancels_a_jump_that_has_not_landed() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "date modified");
    rt.key(plain(Key::Enter));
    rt.key(plain(Key::Escape));
    rt.frame(0.1);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert!(rt.state.settings_search.query.text.is_empty());
    assert!(rt.find("settings-tab-general").is_some(), "tabs are back");
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "the cancelled jump leaves the field focused"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Setting(Setting::ShowModified))
            .is_none(),
        "the cancelled target does not pulse"
    );
}

#[test]
fn a_rule_jump_follows_the_chosen_rule_across_a_reload() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha");
    key(&mut rt, plain(Key::Enter));
    // A config reload before the jump lands reorders the rules.
    rt.state.rules.rules.swap(0, 1);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("rule-alpha-0"),
        "the jump lands on the rule that was chosen, wherever it now sits"
    );
    assert!(inside(&rt, "rule-alpha-0", "settings-scroll"));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(1))
            .is_some(),
        "the chosen rule is the one that pulses"
    );
}

#[test]
fn a_search_jump_focuses_a_read_only_rule_row() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/a\"\n    layout grid\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    // A file that stops parsing keeps its last-good rules on show, read only.
    rt.state.rule_error = Some("config.kdl did not parse".to_owned());
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "here");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert!(rt.state.rules_read_only());
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("rule-here-0"),
        "the read-only rule row takes focus on a search jump"
    );
    assert!(inside(&rt, "rule-here-0", "settings-scroll"));
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_some()
    );
}

#[test]
fn typing_a_new_query_cancels_a_jump_that_has_not_landed() {
    let dir = fixture();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "date modified");
    rt.state.settings_search.query.anchor = 0;
    rt.state.settings_search.query.focus = rt.state.settings_search.query.text.len();
    rt.key(plain(Key::Enter));
    rt.key(KeyEvent {
        key: Key::Text("folder".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings_search.query_text(), "folder");
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "the cancelled jump leaves the field focused"
    );
    assert!(
        rt.find("settings-search-list").is_some(),
        "the new query's results are up"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Setting(Setting::ShowModified))
            .is_none(),
        "the old target does not pulse"
    );
}

#[test]
fn a_jump_is_skipped_when_its_rule_is_gone_before_it_lands() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha");
    key(&mut rt, plain(Key::Enter));
    // A config reload removes the chosen rule before the jump lands.
    rt.state.rules.rules.remove(0);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "no other rule takes focus in place of the removed one"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_none(),
        "the replacement at the old index does not pulse"
    );
}

#[test]
fn a_rule_jump_is_skipped_when_a_duplicate_name_inherits_the_chosen_key() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"alpha\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha");
    key(&mut rt, plain(Key::Enter));
    // A config reload removes the chosen rule before the jump lands; the other rule
    // named "alpha" slides up and takes its place and its row key.
    rt.state.rules.rules.remove(0);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_label(&rt).as_deref(),
        Some("Search settings"),
        "the jump does not land on the other rule that shares the chosen rule's name"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_none(),
        "the survivor does not pulse in place of the removed rule"
    );
}

#[test]
fn a_rule_jump_follows_a_chosen_rule_across_a_reorder_of_its_duplicate_name() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"alpha\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha /b");
    key(&mut rt, plain(Key::Enter));
    // A config reload swaps the two rules named "alpha": the chosen rule slides into
    // the first place and its row key changes with its place.
    rt.state.rules.rules.swap(0, 1);
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("rule-alpha-0"),
        "the jump lands on the chosen rule, not the other rule with its name"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_some(),
        "the chosen rule is the one that pulses"
    );
}

#[test]
fn a_config_reload_keeps_the_highlight_on_the_chosen_rule() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"alpha\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha");
    let hits = rt.state.settings_search_hits();
    assert_eq!(hits.len(), 2, "both rules match");
    key(&mut rt, plain(Key::Down));
    assert_eq!(
        selected_search_index(&rt),
        Some(1),
        "the second rule is highlighted"
    );

    // A config reload swaps the two rules named "alpha": the highlighted rule slides
    // into the first place, and the tied results swap under it.
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/b\"\n    layout list\n}\n\n\
         folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n",
    )
    .unwrap();
    rt.state.store = crate::config::Store::at(dir.path().to_path_buf());
    rt.state.apply_config();

    assert_eq!(
        selected_search_index(&rt),
        Some(0),
        "the highlight follows the chosen rule to its new place"
    );
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(rt.state.settings, Some(SettingsTab::Rules));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("rule-alpha-0"),
        "Enter opens the highlighted rule, not the other rule with its name"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_some(),
        "the chosen rule pulses at its new place"
    );
}

#[test]
fn a_config_reload_clears_the_highlight_when_its_rule_is_gone() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "folder-rule");
    let hits = rt.state.settings_search_hits();
    assert_eq!(hits[0].target, SettingsTarget::FolderRules);
    assert_eq!(hits[1].target, SettingsTarget::Rule(0));
    key(&mut rt, plain(Key::Down));
    assert_eq!(
        selected_search_index(&rt),
        Some(1),
        "the alpha rule is highlighted"
    );

    // A config reload removes the highlighted rule while other results stay listed.
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    rt.state.store = crate::config::Store::at(dir.path().to_path_buf());
    rt.state.apply_config();

    assert!(
        !rt.state.settings_search_hits().is_empty(),
        "the other results stay up"
    );
    assert_eq!(
        selected_search_index(&rt),
        None,
        "no other result takes the highlight"
    );
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 25);
    assert_eq!(
        rt.state.settings,
        Some(SettingsTab::General),
        "Enter with no highlighted result does not jump"
    );
    assert_eq!(rt.state.settings_search.query_text(), "folder-rule");
    assert_eq!(focused_label(&rt).as_deref(), Some("Search settings"));
}

#[test]
fn a_config_reload_clears_a_landed_rule_pulse() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"alpha\" {\n    match path=\"/a\"\n    layout grid\n}\n\n\
         folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    let (app, _) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "alpha");
    key(&mut rt, plain(Key::Enter));
    settle(&mut rt, 3);
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_some(),
        "the jump lands and pulses the chosen rule"
    );

    // A config reload removes the pulsing rule while its pulse is still running.
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"beta\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();
    rt.state.store = crate::config::Store::at(dir.path().to_path_buf());
    rt.state.apply_config();
    settle(&mut rt, 3);

    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::Rule(0))
            .is_none(),
        "the rule that slides into the pulsing rule's place does not pulse"
    );
}
