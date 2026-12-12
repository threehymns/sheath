use super::helpers::*;
use rune::accesskit::Role;
use std::fs;

/// Tabs until `key` holds focus, the way the sidebar's Tab tests walk the stops.
fn tab_until_focused(rt: &mut rune::Runtime<crate::app::App>, key: &str) -> bool {
    for _ in 0..80 {
        rt.key(rune::KeyEvent {
            key: rune::Key::Tab,
            mods: rune::Mods::default(),
        });
        rt.frame(0.05);
        let tree = rt.accessibility_tree();
        let author = tree
            .nodes
            .iter()
            .find_map(|(id, node)| {
                (*id == tree.focus).then_some(node.author_id().map(str::to_owned))
            })
            .flatten();
        if author.as_deref() == Some(key) {
            return true;
        }
    }
    false
}

fn a11y_node<'a>(tree: &'a rune::accesskit::TreeUpdate, key: &str) -> &'a rune::accesskit::Node {
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

#[test]
fn an_editor_closes_when_the_config_file_changes_under_it() {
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

    let wake: rune::Waker = std::sync::Arc::new(|| {});
    rt.state.store.watch(wake);
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"added\" {\n    match path=\"/new\"\n    layout list\n}\n\
         folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n",
    )
    .unwrap();
    let mut reloaded = false;
    for _ in 0..100 {
        rt.frame(0.02);
        if rt.state.rule_edit.is_none() {
            reloaded = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        reloaded,
        "the watcher reported the change and the editor closed"
    );
    rt.frame(0.05);
    assert!(
        rt.find("rules-no-match").is_some(),
        "the tab says why the editor closed"
    );

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        text.contains("\"added\""),
        "the rule written in the editor survives: {text}"
    );
    assert!(
        text.contains("\"first\""),
        "and so does the one that was open: {text}"
    );
}

#[test]
fn the_rules_tab_edits_a_rule_in_place() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/edited/**".to_owned();
    rt.state.apply_rule_fields();
    click(&mut rt, "rule-field-name");

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        !text.contains("/edited/**"),
        "the file waits for Save: {text}"
    );

    click(&mut rt, "rule-editor-save");

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(text.contains("path=\"/edited/**\""), "{text}");
    assert_eq!(
        rt.state.rules.rules[0].matches[0].path.as_deref(),
        Some("/edited/**"),
        "the open folder reads the edit back: {text}"
    );
    assert!(rt.state.rule_edit.is_none(), "saving closes the form");
}

#[test]
fn the_rule_editor_picks_a_property_value_from_a_list() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.frame(0.3);

    click(&mut rt, "prop-select-layout-trigger");
    assert_eq!(
        rt.state.rule_edit.as_ref().expect("the form is open").menu,
        Some(crate::app::RuleMenu::Prop(crate::app::RuleProp::Layout)),
        "the field opens the property's list"
    );
    click(&mut rt, "option1");
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .draft
            .props
            .layout,
        crate::rules::Prop::Set(crate::app::Layout::Grid),
        "picking a value moves the draft"
    );
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        !text.contains("layout grid"),
        "the file waits for Save: {text}"
    );

    click(&mut rt, "rule-editor-save");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(text.contains("layout grid"), "{text}");
}

#[test]
fn the_rule_editor_removes_a_property_from_the_rule() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n    sort size\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.frame(0.3);

    let (x, y) = rt.find("prop-layout").expect("the property has a line");
    rt.pointer_move(x, y);
    rt.frame(0.1);
    click(&mut rt, "clear-prop-layout");
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .draft
            .props
            .layout,
        crate::rules::Prop::Unset,
        "removing takes the property out of the draft"
    );
    assert!(
        rt.find("prop-layout").is_none(),
        "and its line off the form"
    );
    assert!(
        rt.find("clear-prop-layout").is_none(),
        "a property the rule no longer sets has nothing to remove"
    );

    click(&mut rt, "rule-editor-save");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        !text.contains("layout grid"),
        "the property left the rule: {text}"
    );
    assert!(
        text.contains("sort size"),
        "the other property stays: {text}"
    );
}

#[test]
fn the_rule_editor_adds_a_property_from_the_menu() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.frame(0.3);

    assert!(
        rt.find("prop-sort").is_none(),
        "a property the rule leaves unset has no line"
    );
    click(&mut rt, "add-property-trigger");
    assert_eq!(
        rt.state.rule_edit.as_ref().expect("the form is open").menu,
        Some(crate::app::RuleMenu::AddProperty),
        "the button opens the menu of properties"
    );
    click(&mut rt, "option1");
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .draft
            .props
            .sort,
        crate::rules::Prop::Set(crate::rules::SortKey::Name),
        "adding sets the property"
    );
    assert!(
        rt.find("prop-sort").is_some(),
        "and puts a line for it on the form"
    );

    click(&mut rt, "rule-editor-save");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(text.contains("sort name"), "the rule took it: {text}");
}

#[test]
fn the_rule_editor_adds_and_removes_a_matcher() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    click(&mut rt, "add-match");
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .draft
            .matches
            .len(),
        2
    );
    rt.state
        .rule_fields_mut()
        .get_mut("m1.path")
        .expect("the new matcher's path field")
        .text = "~/second".to_owned();
    rt.state.apply_rule_fields();

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        !text.contains("~/second"),
        "the file waits for Save: {text}"
    );

    click(&mut rt, "rule-editor-save");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(text.contains("path=\"~/second\""), "{text}");

    click(&mut rt, "rule-here-0");
    let (x, y) = rt
        .find("rule-field-m1.path")
        .expect("the matcher has a line");
    rt.pointer_move(x, y);
    rt.frame(0.1);
    click(&mut rt, "remove-m1");
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .draft
            .matches
            .len(),
        1
    );

    click(&mut rt, "rule-editor-save");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(!text.contains("~/second"), "the removal is saved: {text}");
}

#[test]
fn a_rule_editor_writes_nothing_until_it_is_saved() {
    let dir = fixture();
    let original = "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    assert!(
        rt.find("rule-editor-save").is_none(),
        "a form with no changes has nothing to save"
    );
    assert!(
        rt.find("rule-editor-cancel").is_some(),
        "and Cancel is there to close it"
    );

    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/typed".to_owned();
    rt.state.apply_rule_fields();
    click(&mut rt, "rule-field-name");

    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "typing does not touch the file"
    );
    assert_eq!(
        rt.state.rules.rules[0].matches[0].path.as_deref(),
        Some("/old"),
        "the folder on screen still resolves the saved rule"
    );
    assert!(
        rt.state
            .rule_edit
            .as_ref()
            .expect("the form is open")
            .dirty(),
        "the draft differs from the rule as it opened"
    );
    assert!(
        rt.find("rule-editor-save").is_some(),
        "the form offers Save once it has changes"
    );
}

#[test]
fn the_rule_editor_refuses_a_match_that_names_nothing() {
    let dir = fixture();
    let original = "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    click(&mut rt, "add-match");
    click(&mut rt, "rule-editor-save");

    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "a match that names nothing is not written"
    );
    assert!(rt.state.rule_edit.is_some(), "the form stays open");
    assert!(
        rt.find("rule-editor-error").is_some(),
        "the form says why it refused"
    );
}

#[test]
fn the_rule_editor_refuses_a_count_that_is_not_a_number() {
    let dir = fixture();
    let original =
        "folder-rule \"here\" {\n    match path=\"/old\" min-items=2\n    layout grid\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    rt.state
        .rule_fields_mut()
        .get_mut("m0.min-items")
        .expect("the matcher's min-items field")
        .text = "abc".to_owned();
    rt.state.apply_rule_fields();
    click(&mut rt, "rule-field-name");
    assert!(
        rt.find("rule-editor-error").is_none(),
        "a draft is not judged while it is typed"
    );
    click(&mut rt, "rule-editor-save");

    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "the file still holds the number it had"
    );
    assert!(rt.state.rule_edit.is_some(), "the form stays open");
    assert!(
        rt.find("rule-editor-error").is_some(),
        "the form says the count needs a whole number"
    );
}

#[test]
fn a_refused_save_says_why_without_moving_the_form() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    click(&mut rt, "add-match");
    assert!(
        rt.find("rule-editor-error").is_none(),
        "adding a match says nothing until Save is pressed"
    );
    let (before, _) = rt
        .presented("rule-field-m0.path")
        .expect("the first matcher's line is drawn");
    let (slot, _) = rt
        .presented("rule-editor-problem")
        .expect("the line for a refusal keeps its place");

    click(&mut rt, "rule-editor-save");

    let (message, _) = rt
        .presented("rule-editor-error")
        .expect("the form says why it refused");
    assert!(
        message[3] <= slot[3] + 0.5,
        "the message is one line in the line kept for it: {message:?} in {slot:?}"
    );
    assert!(
        message[0] + message[2] <= slot[0] + slot[2] + 0.5,
        "and fits across it, so nothing of it is cut off: {message:?} in {slot:?}"
    );
    let (after, _) = rt
        .presented("rule-field-m0.path")
        .expect("the first matcher's line is still drawn");
    assert!(
        (before[1] - after[1]).abs() < 0.5,
        "the rows under the message stayed where they were: {before:?} then {after:?}"
    );
}

#[test]
fn cancelling_the_rule_editor_leaves_the_file_alone() {
    let dir = fixture();
    let original = "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/changed".to_owned();
    rt.state.apply_rule_fields();
    click(&mut rt, "rule-field-name");
    click(&mut rt, "rule-editor-cancel");

    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "Cancel writes nothing"
    );
    assert!(rt.state.rule_edit.is_none(), "Cancel closes the form");

    click(&mut rt, "rule-here-0");
    let reopened = rt.state.rule_edit.as_ref().expect("the form is open");
    assert_eq!(
        reopened
            .fields
            .get("m0.path")
            .map(|field| field.text.as_str()),
        Some("/old"),
        "the form opens on the rule as it was"
    );
    assert!(!reopened.dirty(), "there is nothing to save");
}

#[test]
fn a_dirty_rule_form_refuses_another_row_a_new_rule_and_another_tab() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n\
         folder-rule \"there\" {\n    match path=\"/new\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/edited".to_owned();
    rt.state.apply_rule_fields();
    assert!(
        rt.state.rule_edit.as_ref().is_some_and(|edit| edit.dirty()),
        "the draft is dirty"
    );

    click(&mut rt, "rule-there-0");
    assert_eq!(
        rt.state.rule_edit.as_ref().map(|edit| edit.index),
        Some(0),
        "opening another row does not replace the dirty draft"
    );
    assert_eq!(
        rt.state
            .rule_edit
            .as_ref()
            .and_then(|edit| edit.fields.get("m0.path"))
            .map(|field| field.text.as_str()),
        Some("/edited"),
        "and the typed path is still there"
    );

    click(&mut rt, "add-folder-rule");
    assert_eq!(
        rt.state.rule_edit.as_ref().map(|edit| edit.index),
        Some(0),
        "a new rule does not replace the dirty draft either"
    );
    assert!(
        !rt.state.rule_edit.as_ref().is_some_and(|edit| edit.new),
        "no new-rule form took its place"
    );
}

#[test]
fn a_dirty_rule_form_keeps_the_rules_tab_when_another_is_picked() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/edited".to_owned();
    rt.state.apply_rule_fields();

    click(&mut rt, "settings-tab-general");
    assert_eq!(
        rt.state.settings,
        Some(crate::app::SettingsTab::Rules),
        "the tab switch refuses while the draft is dirty"
    );
    assert!(
        rt.state.rule_edit.is_some(),
        "and the form stays open on the tab it belongs to"
    );

    // Cancelling the draft frees the tab again, as cancelling always has.
    click(&mut rt, "rule-editor-cancel");
    click(&mut rt, "settings-tab-general");
    assert_eq!(
        rt.state.settings,
        Some(crate::app::SettingsTab::General),
        "once clean of the draft, the tab switches"
    );
}

#[test]
fn the_settings_scrim_discards_a_rule_form_before_the_settings() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    assert!(rt.state.rule_edit.is_some(), "the form is open");

    let ([x, y, ..], _) = rt.presented("settings-scrim").expect("the scrim is drawn");
    rt.pointer_down(x + 4.0, y + 4.0);
    rt.pointer_up(x + 4.0, y + 4.0);
    rt.frame(0.1);

    assert!(
        rt.state.rule_edit.is_none(),
        "the scrim dismisses the form, as Escape does"
    );
    assert_eq!(
        rt.state.settings,
        Some(crate::app::SettingsTab::Rules),
        "and the settings stay up around where it was"
    );
}

#[test]
fn the_rule_picker_walks_by_page_home_and_end_and_scrolls() {
    let dir = fixture();
    let mut config = String::new();
    for at in 0..30 {
        config.push_str(&format!(
            "folder-rule \"r{at}\" {{\n    match path=\"/p{at}\"\n    layout list\n}}\n"
        ));
    }
    fs::write(dir.path().join("config.kdl"), config).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.open_rule_picker();
    rt.frame(0.1);
    assert_eq!(rt.state.rule_picker, Some(0));

    let key = |rt: &mut rune::Runtime<crate::app::App>, key: rune::Key| {
        rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        rt.frame(0.1);
    };
    key(&mut rt, rune::Key::PageDown);
    assert_eq!(rt.state.rule_picker, Some(5), "PageDown walks five rules");
    key(&mut rt, rune::Key::PageUp);
    assert_eq!(rt.state.rule_picker, Some(0), "PageUp walks five back");
    key(&mut rt, rune::Key::End);
    assert_eq!(rt.state.rule_picker, Some(29), "End is the last rule");
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    let (viewport, _) = rt
        .presented("rule-picker-scroll")
        .expect("the picker list scrolls");
    let (last, _) = rt
        .presented("rule-picker-29")
        .expect("the last rule is drawn");
    assert!(
        last[1] >= viewport[1] - 0.5 && last[1] + last[3] <= viewport[1] + viewport[3] + 0.5,
        "the highlight scrolled into view: {last:?} in {viewport:?}"
    );
    key(&mut rt, rune::Key::Home);
    assert_eq!(rt.state.rule_picker, Some(0), "Home is the first rule");
}

#[test]
fn the_rule_editor_says_which_sections_are_empty() {
    let dir = fixture();
    fs::write(dir.path().join("config.kdl"), "folder-rule \"here\" {\n}\n").unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);

    assert!(
        rt.find("no-matches").is_some(),
        "the match section says it is empty"
    );
    assert!(
        rt.find("no-excludes").is_some(),
        "and so does the exclude section"
    );
    assert!(
        rt.find("no-properties").is_some(),
        "and the properties section"
    );

    click(&mut rt, "add-match");
    assert!(
        rt.find("no-matches").is_none(),
        "a match fills the match section"
    );
    click(&mut rt, "add-exclude");
    assert!(
        rt.find("no-excludes").is_none(),
        "an exclude fills the exclude section"
    );
}

#[test]
fn a_rule_row_opens_on_return_and_moves_on_alt_arrows() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n\
         folder-rule \"there\" {\n    match path=\"/new\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");
    rt.frame(0.1);

    assert!(
        tab_until_focused(&mut rt, "rule-here-0"),
        "Tab reaches the first rule row"
    );
    let tree = rt.accessibility_tree();
    let row = a11y_node(&tree, "rule-here-0");
    assert_eq!(row.role(), Role::ListItem);
    assert_eq!(row.label(), Some("here"), "the row reads its summary");

    // Return on the focused row opens its editor, as a press does, instead of
    // reaching the settings' Done button behind it.
    rt.key(rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.rule_edit.as_ref().map(|edit| edit.index),
        Some(0),
        "Return opened the focused row's form"
    );
    assert_eq!(
        rt.state.settings,
        Some(crate::app::SettingsTab::Rules),
        "and the settings stayed open around it"
    );
    click(&mut rt, "rule-editor-cancel");

    // Alt+Down moves the row below the next one in its section, in the file too.
    assert!(
        tab_until_focused(&mut rt, "rule-here-0"),
        "Tab reaches the row again after its form closed"
    );
    rt.key(rune::KeyEvent {
        key: rune::Key::Down,
        mods: rune::Mods {
            alt: true,
            ..rune::Mods::default()
        },
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state
            .rules
            .rules
            .iter()
            .filter_map(|rule| rule.name.as_deref())
            .collect::<Vec<_>>(),
        ["there", "here"],
        "Alt+Down moved the row down one place"
    );
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let there = text.find("\"there\"").expect("the other rule is written");
    let here = text.rfind("\"here\"").expect("the moved rule is written");
    assert!(there < here, "the file holds the new order: {text}");

    // Alt+Up carries it back.
    assert!(
        tab_until_focused(&mut rt, "rule-here-0"),
        "Tab reaches the moved row"
    );
    rt.key(rune::KeyEvent {
        key: rune::Key::Up,
        mods: rune::Mods {
            alt: true,
            ..rune::Mods::default()
        },
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state
            .rules
            .rules
            .iter()
            .filter_map(|rule| rule.name.as_deref())
            .collect::<Vec<_>>(),
        ["here", "there"],
        "Alt+Up moved the row back to the top"
    );
}

#[test]
fn the_rule_picker_is_a_dialog_whose_rows_read_as_buttons() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    layout grid\n}\n\
         folder-rule \"there\" {\n    match path=\"/new\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.open_rule_picker();
    rt.frame(0.1);
    assert_eq!(rt.state.rule_picker, Some(0));

    let tree = rt.accessibility_tree();
    let panel = a11y_node(&tree, "rule-picker");
    assert_eq!(panel.role(), Role::Dialog);
    assert_eq!(panel.label(), Some("Rules"));

    let first = a11y_node(&tree, "rule-picker-0");
    assert_eq!(first.role(), Role::Button);
    assert_eq!(
        first.label(),
        Some("here: match path=/old  layout grid, selected"),
        "the highlighted row names itself and its details, as the pick sheet's rows do"
    );
    let second = a11y_node(&tree, "rule-picker-1");
    assert_eq!(second.role(), Role::Button);
    assert_eq!(
        second.label(),
        Some("there: match path=/new  layout list"),
        "an unhighlighted row carries no selected suffix"
    );
}
