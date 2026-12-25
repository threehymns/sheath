use super::helpers::*;
use rune::{Key, KeyEvent, Mods};
use std::fs;

#[test]
fn clicking_a_rule_opens_its_editor() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (row, _) = rt.presented("rule-first-0").expect("the row is drawn");
    assert!(
        (row[3] - 48.0).abs() < 0.5,
        "a row is 48 points tall: {}",
        row[3]
    );
    click(&mut rt, "rule-second-0");

    assert_eq!(
        rt.state.rule_edit.as_ref().map(|edit| edit.index),
        Some(1),
        "a press anywhere on the row opens that rule's form"
    );
    assert!(
        rt.find("rule-editor-1").is_some(),
        "the form is on screen under the row"
    );
}

#[test]
fn deleting_a_rule_asks_first() {
    let dir = fixture();
    let original = "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
                    folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (x, y) = rt.find("rule-first-0").expect("the row is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.1);
    click(&mut rt, "delete-rule-0");
    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "the first press only asks"
    );
    assert!(
        rt.find("confirm-delete-rule-0").is_some(),
        "the row asks before removing the rule"
    );

    click(&mut rt, "cancel-delete-rule-0");
    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "Cancel leaves the file byte for byte as it was"
    );
    assert!(
        rt.find("confirm-delete-rule-0").is_none(),
        "Cancel closes the question"
    );

    let (x, y) = rt.find("rule-first-0").expect("the row is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.1);
    click(&mut rt, "delete-rule-0");
    click(&mut rt, "confirm-delete-rule-0");

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        !text.contains("\"first\""),
        "the confirmed rule is gone: {text}"
    );
    assert!(text.contains("\"second\""), "the other rule stayed: {text}");
}

#[test]
fn escape_closes_the_rule_editor_before_the_panel() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");
    click(&mut rt, "rule-first-0");
    assert!(rt.state.rule_edit.is_some(), "the form is open");

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);

    assert!(rt.state.rule_edit.is_none(), "Escape closes the form");
    assert_eq!(
        rt.state.settings,
        Some(crate::app::SettingsTab::Rules),
        "and leaves the panel open on the Rules tab behind it"
    );
}

#[test]
fn a_long_rules_tab_virtualizes_and_reveals_an_offscreen_rule() {
    let dir = fixture();
    let path = crate::rules::quote(&dir.path().display().to_string());
    let mut config = String::new();
    for i in 0..80 {
        let pattern = if i == 70 {
            path.clone()
        } else {
            crate::rules::quote(&format!("/elsewhere-{i}"))
        };
        config.push_str(&format!(
            "folder-rule \"r{i:02}\" {{\n    match path={pattern}\n    layout list\n}}\n"
        ));
    }
    fs::write(dir.path().join("config.kdl"), config).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    assert!(
        rt.find("rule-r00-0").is_some(),
        "the first rule is mounted on screen"
    );
    assert!(
        rt.find("rule-r79-0").is_none(),
        "a far offscreen rule is not built by the virtual list"
    );

    rt.state.show_folder_rules();
    for _ in 0..20 {
        rt.frame(0.1);
    }
    let (viewport, _) = rt
        .presented("settings-scroll")
        .expect("the settings page scrolls");
    let (row, _) = rt
        .presented("rule-r70-0")
        .expect("the revealed rule is mounted");
    assert!(
        row[1] >= viewport[1] - 0.5 && row[1] + row[3] <= viewport[1] + viewport[3] + 0.5,
        "the revealed rule is scrolled into view: {row:?} in {viewport:?}"
    );
    assert!(
        rt.find("rule-r00-0").is_none(),
        "the rows left far behind are unmounted again"
    );
}
