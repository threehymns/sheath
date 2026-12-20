use super::helpers::*;
use crate::app::{App, SettingsTab};
use crate::settings::Setting;
use crate::settings_search::SettingsTarget;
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
