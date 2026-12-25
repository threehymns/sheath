use super::helpers::*;
use crate::app::Layout;
use crate::config::{self, Store};
use crate::rules::{Rules, quote};
use crate::settings::{Setting, Settings};
use rune_kit::SortDir;
use std::fs;
use std::path::Path;

fn rules(text: &str) -> Rules {
    let doc: kdl::KdlDocument = text.parse().expect("the test's KDL parses");
    Rules::parse(&doc).expect("the test's rules parse")
}

#[test]
fn display_rows_match_rule_keys_and_follow_in_place_changes() {
    let mut rules = rules(
        "folder-rule {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"named\" {\n    match path=\"/a\"\n    layout list\n}\n",
    );
    let check = |rules: &Rules, label: &str| {
        let rows = rules.display_rows();
        assert_eq!(rows.len(), rules.rules.len());
        for (index, rule) in rules.rules.iter().enumerate() {
            assert_eq!(
                rows[index].key,
                crate::app::rule_key(&rules.rules, index).unwrap(),
                "{label}: key at {index}"
            );
            assert_eq!(rows[index].summary, rule.summary(), "{label}: summary");
            assert_eq!(rows[index].details, rule.details(), "{label}: details");
        }
        assert_eq!(
            rows[0].key,
            format!("rule-{}-0", rules.rules[0].summary()),
            "{label}: first duplicate"
        );
        assert_eq!(
            rows[1].key,
            format!("rule-{}-1", rules.rules[1].summary()),
            "{label}: second duplicate"
        );
    };
    check(&rules, "parsed");

    rules.rules[0].props.layout = crate::rules::Prop::Set(Layout::List);
    check(&rules, "after an in-place edit");
}

#[test]
fn a_rule_covers_the_folder_and_everything_under_it() {
    let rules = rules("folder-rule \"tree\" {\n    match path=\"/work/**\"\n    layout grid\n}\n");
    for path in ["/work", "/work/projects", "/work/projects/deep"] {
        assert_eq!(
            rules.resolve(Path::new(path), 0).layout,
            Some(Layout::Grid),
            "{path} is under the tree"
        );
    }
    assert_eq!(rules.resolve(Path::new("/workshop"), 0).layout, None);
    assert_eq!(rules.resolve(Path::new("/elsewhere"), 0).layout, None);
}

#[test]
fn a_double_star_crosses_no_segments_at_all() {
    let rules =
        rules("folder-rule \"target\" {\n    match path=\"/work/**/target\"\n    layout grid\n}\n");
    for path in ["/work/target", "/work/a/target", "/work/a/b/target"] {
        assert_eq!(
            rules.resolve(Path::new(path), 0).layout,
            Some(Layout::Grid),
            "{path} is the target, or sits below it"
        );
    }
    assert_eq!(
        rules.resolve(Path::new("/work/other"), 0).layout,
        None,
        "a path that does not end in target is not covered"
    );
}

#[test]
fn asterisks_that_are_not_a_whole_component_stay_in_one_segment() {
    assert!(crate::rules::path_match("/w/x**y", "/w/xay"));
    assert!(
        !crate::rules::path_match("/w/x**y", "/w/x/ay"),
        "a plain `*` stops at a separator"
    );
    assert!(crate::rules::path_match("/w/a***", "/w/abc"));
    assert!(
        !crate::rules::path_match("/w/a***", "/w/a/b"),
        "three asterisks are a plain `*`, not a `**`"
    );
}

#[test]
fn a_leading_double_star_matches_at_any_depth() {
    assert!(crate::rules::path_match(
        "**/node_modules/**",
        "/node_modules/x"
    ));
    assert!(crate::rules::path_match(
        "**/node_modules/**",
        "/a/node_modules/x"
    ));
    assert!(!crate::rules::path_match(
        "**/node_modules/**",
        "/a/node_modules_old/x"
    ));
}

#[test]
fn a_store_with_no_config_folder_refuses_the_write_and_says_so() {
    let mut store = Store::none();
    assert!(
        store.edit(config::CONFIG, |_| {}).is_err(),
        "a store with nowhere to write refuses rather than reporting a save"
    );
    assert!(
        store.write_error.is_some(),
        "and leaves the reason where the panels show it"
    );
}

#[test]
fn saving_a_rule_with_no_config_folder_reports_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.save_layout_rule();
    assert!(
        app.store.write_error.is_some(),
        "the save says why it could not write"
    );
    assert!(
        app.rules.rules.is_empty(),
        "and no rule is claimed as written"
    );
}

#[test]
fn matchers_or_together_and_keys_inside_one_and_together() {
    let rules = rules(
        "folder-rule \"either\" {\n\
         \x20   match path=\"/a\"\n\
         \x20   match path=\"/b\"\n\
         \x20   layout grid\n\
         }\n\
         folder-rule \"both\" {\n\
         \x20   match path=\"/c\" min-items=3\n\
         \x20   layout list\n\
         }\n",
    );
    assert_eq!(rules.resolve(Path::new("/a"), 0).layout, Some(Layout::Grid));
    assert_eq!(rules.resolve(Path::new("/b"), 0).layout, Some(Layout::Grid));
    assert_eq!(rules.resolve(Path::new("/c"), 3).layout, Some(Layout::List));
    assert_eq!(
        rules.resolve(Path::new("/c"), 2).layout,
        None,
        "the count has to hold too"
    );
}

#[test]
fn a_folder_rule_counts_the_folder_rows_while_a_search_is_shown() {
    let dir = fixture();
    let mut app = app(&dir);
    // The pattern goes through the config's own quoting, so a Windows path's backslashes are
    // escaped rather than read as KDL escapes.
    let pattern = quote(&format!("{}/**", dir.path().display()));
    app.rules = rules(&format!(
        "folder-rule \"busy\" {{\n    match path={pattern} min-items=5\n    layout grid\n}}\n"
    ));

    // The read starts before the search parks the rows, and lands while one match is on screen.
    app.reload();
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();

    assert_eq!(
        app.layout,
        Layout::Grid,
        "min-items counted the folder's five rows, not the one match"
    );
}

#[test]
fn an_exclude_vetoes_a_rule_that_would_otherwise_match() {
    let rules = rules(
        "folder-rule \"all but one\" {\n\
         \x20   match path=\"/w/**\"\n\
         \x20   exclude path=\"/w/skip\"\n\
         \x20   layout grid\n\
         }\n",
    );
    assert_eq!(rules.resolve(Path::new("/w"), 0).layout, Some(Layout::Grid));
    assert_eq!(rules.resolve(Path::new("/w/skip"), 0).layout, None);
}

#[test]
fn a_later_rule_wins_property_by_property_and_inherit_undoes_it() {
    let rules = rules(
        "folder-rule \"base\" {\n\
         \x20   match path=\"/w\"\n\
         \x20   layout grid\n\
         \x20   sort modified\n\
         \x20   direction descending\n\
         }\n\
         folder-rule \"narrow\" {\n\
         \x20   match path=\"/w\"\n\
         \x20   sort inherit\n\
         \x20   layout list\n\
         }\n",
    );
    let resolved = rules.resolve(Path::new("/w"), 0);
    assert_eq!(resolved.layout, Some(Layout::List));
    assert_eq!(resolved.sort, None, "inherit cleared what the base set");
    assert_eq!(resolved.direction, Some(SortDir::Descending));
}

#[test]
fn an_entry_rule_speaks_for_one_row() {
    let rules = rules(
        "entry-rule \"config\" {\n\
         \x20   match path=\"/home/u/.config\"\n\
         \x20   hidden #false\n\
         }\n\
         entry-rule \"junk\" {\n\
         \x20   match name=\"*.log\"\n\
         \x20   hidden #true\n\
         }\n",
    );
    let config_entry = crate::rules::EntryRef {
        path: "/home/u/.config",
        name: ".config",
        is_dir: true,
    };
    assert_eq!(rules.hidden(&config_entry), Some(false));
    let junk = crate::rules::EntryRef {
        path: "/home/u/a.log",
        name: "a.log",
        is_dir: false,
    };
    assert_eq!(rules.hidden(&junk), Some(true));
    let other = crate::rules::EntryRef {
        path: "/home/u/a.txt",
        name: "a.txt",
        is_dir: false,
    };
    assert_eq!(rules.hidden(&other), None);
}

#[test]
fn an_unknown_property_names_the_ones_that_work() {
    let doc: kdl::KdlDocument = "folder-rule \"x\" {\n    icon \"rust\"\n}\n"
        .parse()
        .unwrap();
    let error = Rules::parse(&doc).expect_err("icon is not in the schema yet");
    assert!(error.contains("unknown property `icon`"), "{error}");
    assert!(error.contains("layout"), "{error}");
    assert!(error.contains("show-hidden"), "{error}");
}

#[test]
fn saving_a_setting_keeps_comments_and_the_rest_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.kdl");
    fs::write(
        &path,
        "// my settings\nsettings {\n    // keep me\n    show-hidden #false\n}\n\n\
         // the tree\nfolder-rule \"tree\" {\n    match path=\"/w/**\"\n    layout grid\n}\n",
    )
    .unwrap();

    let mut store = Store::at(dir.path().to_path_buf());
    let mut settings = Settings::default();
    settings.show_hidden = true;
    store
        .edit(config::CONFIG, |doc| {
            settings.write(doc, Setting::ShowHidden)
        })
        .expect("the store writes");

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("// my settings"), "{text}");
    assert!(text.contains("// keep me"), "{text}");
    assert!(text.contains("// the tree"), "{text}");
    assert!(text.contains("show-hidden #true"), "{text}");
    assert!(text.contains("folder-rule"), "{text}");
}

#[test]
fn a_file_that_does_not_parse_is_never_written_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.kdl");
    fs::write(&path, "settings {\n    show-hidden #true\n").unwrap();

    let mut store = Store::at(dir.path().to_path_buf());
    let problem = store
        .problem(config::CONFIG)
        .expect("the file does not parse");
    assert!(
        problem.detail.starts_with("line "),
        "the error names the place: {}",
        problem.detail
    );
    assert!(
        problem.report.contains(&path.display().to_string()),
        "and the report names the file: {}",
        problem.report
    );
    assert!(
        store
            .edit(config::CONFIG, |doc| doc.nodes_mut().clear())
            .is_err(),
        "the store refuses to write a document it could not read"
    );
    assert!(
        store.write_error.is_some(),
        "and the refusal is left where the panels show write errors"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "settings {\n    show-hidden #true\n",
        "the file is untouched"
    );
}

#[test]
fn revealing_a_folder_or_entry_opens_the_last_matching_rule() {
    let rules = rules(
        "folder-rule \"base\" {\n    match path=\"/w\"\n    layout grid\n}\n\
         folder-rule \"narrow\" {\n    match path=\"/w\"\n    layout list\n}\n\
         entry-rule \"first\" {\n    match name=\"*.log\"\n    hidden #true\n}\n\
         entry-rule \"second\" {\n    match name=\"*.log\"\n    hidden #false\n}\n",
    );
    assert_eq!(
        rules.resolve(Path::new("/w"), 0).layout,
        Some(Layout::List),
        "the later folder rule decides"
    );
    assert_eq!(
        rules.last_folder(Path::new("/w"), 0),
        Some(1),
        "the reveal opens the deciding folder rule, not the first match"
    );
    let entry = crate::rules::EntryRef {
        path: "/w/a.log",
        name: "a.log",
        is_dir: false,
    };
    assert_eq!(
        rules.hidden(&entry),
        Some(false),
        "the later entry rule decides"
    );
    assert_eq!(
        rules.last_entry(&entry),
        Some(3),
        "the reveal opens the deciding entry rule, not the first match"
    );
}

#[test]
fn a_rule_file_that_breaks_on_reload_leaves_no_rules() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.rules.rules.len(), 1, "the good file's rule is live");

    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/w\"\n    layout sideways\n}\n",
    )
    .unwrap();
    app.store = Store::at(dir.path().to_path_buf());
    app.reload_rules();

    assert!(
        app.rules.rules.is_empty(),
        "a refused file leaves no rules, as it would at startup"
    );
    assert!(
        app.rule_error.is_some(),
        "and the refusal is reported: {:?}",
        app.rule_error
    );
}

#[test]
fn a_folder_rule_decides_the_layout_a_folder_opens_in() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert!(app.is_grid(), "the rule opened the folder in the grid");
}

#[test]
fn an_entry_rule_reveals_a_hidden_folder() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "entry-rule \"secret\" {{\n    match path=\"{}\"\n    hidden #false\n}}\n",
            dir.path().join(".secret").display()
        ),
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert!(
        names(&app).contains(&".secret"),
        "the entry rule shows a dot folder: {:?}",
        names(&app)
    );
    assert!(
        names(&app).contains(&"file2.txt"),
        "the rest of the folder is unchanged"
    );
}

#[test]
fn the_store_notices_a_file_changed_by_someone_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.kdl");
    fs::write(&path, "settings {\n    show-hidden #false\n}\n").unwrap();

    let mut store = Store::at(dir.path().to_path_buf());
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    store.watch(wake);
    fs::write(&path, "settings {\n    show-hidden #true\n}\n").unwrap();

    let mut changed = false;
    for _ in 0..100 {
        if store.poll() {
            changed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(changed, "the watcher reported the change");
    assert!(
        Settings::from_doc(store.doc(config::CONFIG)).show_hidden,
        "the changed setting is read"
    );
}

#[test]
fn a_file_that_breaks_after_it_loaded_is_never_written_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.kdl");
    fs::write(&path, "settings {\n    show-hidden #false\n}\n").unwrap();

    let mut store = Store::at(dir.path().to_path_buf());
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    store.watch(wake);
    let broken = "settings {\n    show-hidden #true\n";
    fs::write(&path, broken).unwrap();

    for _ in 0..100 {
        if store.poll() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    assert!(
        store.error(config::CONFIG).is_some(),
        "the text that does not parse is reported"
    );
    assert!(
        !store.writable(config::CONFIG),
        "a file that does not parse is read only"
    );
    assert!(
        store.edit(config::CONFIG, |_| {}).is_err(),
        "the save is refused"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        broken,
        "the half-finished edit is still on disk"
    );
}

#[test]
fn a_failed_write_is_the_stores_error_not_a_rule_error() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #false\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    // Atomic writes rename a uniquely named temp over config.kdl; a folder standing at
    // the target path refuses the rename, which is the failure under test.
    let target = dir.path().join("config.kdl");
    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();

    app.save_layout_rule();
    assert!(
        app.store.write_error.is_some(),
        "the store says why it failed"
    );
    assert!(
        app.rule_error.is_none(),
        "a write failure is not a file that does not parse: {:?}",
        app.rule_error
    );
    assert!(app.rules.rules.is_empty(), "nothing reached the file");
}

#[test]
fn a_failed_rule_edit_is_the_stores_error_too() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    // As above: a folder at the target path refuses the atomic rename.
    let target = dir.path().join("config.kdl");
    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();

    app.open_rule_edit(0);
    app.save_rule_edit();
    assert!(
        app.store.write_error.is_some(),
        "the store says why it failed"
    );
    assert!(
        app.rule_error.is_none(),
        "a write failure is not a file that does not parse: {:?}",
        app.rule_error
    );
    assert_eq!(app.rules.rules.len(), 1, "the rule is still listed");
    assert!(
        app.rule_edit.is_some(),
        "the form and its unsaved draft stay open"
    );
}

#[test]
fn a_rule_name_with_a_quote_or_backslash_survives_the_save() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.save_layout_rule();
    assert_eq!(app.rules.rules.len(), 1, "the tab wrote a rule");
    app.open_rule_edit(0);
    app.rule_fields_mut()
        .get_mut("name")
        .expect("the name field")
        .text = "odd \"name\" \\ here".to_owned();
    app.apply_rule_fields();
    app.save_rule_edit();

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let doc: kdl::KdlDocument = text.parse().expect("the file still parses");
    let name = doc.nodes()[0].get(0).and_then(|entry| entry.as_string());
    assert_eq!(name, Some("odd \"name\" \\ here"), "{text}");
    assert_eq!(app.rules.rules.len(), 1, "the rule reads back: {text}");
}

#[test]
fn saving_the_layout_as_a_rule_writes_one_that_applies() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.layout = Layout::Grid;
    app.save_layout_rule();

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        text.contains("folder-rule {"),
        "the rule is unnamed: {text}"
    );
    assert!(text.contains("layout grid"), "{text}");
    assert!(!app.rules.rules.is_empty(), "the rule is live");
    assert!(app.is_grid());
}

#[test]
fn saving_the_layout_twice_replaces_the_rule_instead_of_duplicating_it() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.layout = Layout::Grid;
    app.save_layout_rule();
    app.layout = Layout::List;
    app.save_layout_rule();

    assert_eq!(app.rules.rules.len(), 1, "one rule for this folder");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert_eq!(text.matches("folder-rule").count(), 1, "{text}");
    assert!(
        text.contains("layout list"),
        "the second save is the word: {text}"
    );
    assert_eq!(
        app.rules.rules[0].props.layout,
        crate::rules::Prop::Set(Layout::List)
    );
}

#[test]
fn pinning_an_entry_the_other_way_replaces_its_rule() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.select_id("f:.secret");
    app.pin_entry(false);
    app.reload();
    app.settle_scan();
    app.select_id("f:.secret");
    app.pin_entry(true);

    assert_eq!(app.rules.rules.len(), 1, "one rule for this entry");
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert_eq!(text.matches("entry-rule").count(), 1, "{text}");
    assert!(
        text.contains("hidden #true"),
        "the second pin is the word: {text}"
    );
}

#[test]
fn a_rule_after_a_final_node_without_a_newline_keeps_the_file_parsing() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #false\n}",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);

    app.save_layout_rule();
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    text.parse::<kdl::KdlDocument>()
        .unwrap_or_else(|err| panic!("{err}\n{text}"));
    assert_eq!(app.rules.rules.len(), 1, "the rule reads back: {text}");
}

#[test]
fn pinning_an_entry_writes_an_entry_rule_that_applies() {
    let dir = fixture();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.select_id("f:.secret");
    app.pin_entry(false);
    app.reload();
    app.settle_scan();

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(text.contains("entry-rule {"), "the rule is unnamed: {text}");
    assert!(text.contains("hidden #false"), "{text}");
    assert!(names(&app).contains(&".secret"), "the pinned entry shows");
}

#[test]
fn a_toolbar_change_in_a_ruled_folder_lasts_for_the_visit() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();

    let (mut app, _path) = app_in_config_dir(&dir);
    assert!(app.is_grid());
    app.toggle_layout();
    assert!(!app.is_grid(), "the toolbar overrides for the visit");

    let here = app.cwd.clone();
    let other = dir.path().join("alpha");
    app.navigate(other);
    app.back();
    assert!(app.cwd == here);
    assert!(app.is_grid(), "the rule wins again on the next visit");
}

#[test]
fn resetting_a_setting_leaves_a_ruled_folder_alone() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();

    let (mut app, _path) = app_in_config_dir(&dir);
    assert!(app.is_grid());
    app.reset_setting(Setting::ZebraStripes);
    assert!(
        app.is_grid(),
        "the rule still decides the layout after a reset"
    );
}

#[test]
fn an_entry_rule_cannot_name_a_count() {
    let doc: kdl::KdlDocument = "entry-rule \"x\" {\n    match min-items=3\n    hidden #true\n}\n"
        .parse()
        .unwrap();
    let error = Rules::parse(&doc).expect_err("min-items is a folder matcher");
    assert!(error.contains("min-items"), "{error}");
    assert!(error.contains("folder rules"), "{error}");
}

#[test]
fn a_rule_reads_back_from_the_text_the_editor_writes() {
    let rules = rules(
        "folder-rule \"tree\" {\n    match path=\"/w/**\" min-items=2\n    layout grid\n    sort modified\n    direction descending\n    show-hidden #true\n}\n\
         entry-rule \"logs\" {\n    match name=\"*.log\" kind=\"file\" extension=\"log\"\n    exclude path=\"/w/keep.log\"\n    hidden #false\n}\n",
    );
    let text: String = rules.rules.iter().map(|rule| rule.to_kdl()).collect();
    let doc: kdl::KdlDocument = text.parse().unwrap_or_else(|err| panic!("{err}\n{text}"));
    let again = Rules::parse(&doc).expect("the editor's text parses");

    assert_eq!(again.rules.len(), 2);
    assert_eq!(again.rules[0].props.layout, rules.rules[0].props.layout);
    assert_eq!(again.rules[1].matches[0].name.as_deref(), Some("*.log"));
    assert_eq!(
        again.rules[1].excludes[0].path.as_deref(),
        Some("/w/keep.log")
    );
}

#[test]
fn sorting_in_a_layout_ruled_folder_does_not_freeze_the_ruled_layout_into_the_views_file() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    layout grid\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();

    let (mut app, _path) = app_in_config_dir(&dir);
    assert!(app.is_grid(), "the rule opened the folder in the grid");
    app.sort_by("size");

    let view = app.views.get(dir.path());
    assert_eq!(
        view.layout, None,
        "the ruled layout is not frozen as this folder's remembered layout: {view:?}"
    );
    assert_eq!(
        view.sort,
        Some(crate::rules::SortKey::Size),
        "only the changed sort is remembered"
    );

    // The rule still decides the layout on the next visit.
    app.navigate(dir.path().join("alpha"));
    app.back();
    assert!(app.is_grid(), "the rule wins the layout again");
}

#[test]
fn toggling_layout_in_a_sort_ruled_folder_does_not_freeze_the_ruled_sort() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        format!(
            "folder-rule \"here\" {{\n    match path=\"{}\"\n    sort size\n    direction descending\n}}\n",
            dir.path().display()
        ),
    )
    .unwrap();

    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.sort,
        ("size".to_owned(), SortDir::Descending),
        "the rule opened the folder sorted by size, descending"
    );
    app.toggle_layout();

    let view = app.views.get(dir.path());
    assert_eq!(
        view.sort, None,
        "the ruled sort is not frozen as this folder's remembered sort: {view:?}"
    );
    assert_eq!(view.direction, None, "nor its ruled direction");
    assert!(
        view.layout.is_some(),
        "only the changed layout is remembered"
    );
}

#[test]
fn a_typo_top_level_node_is_reported_as_an_unknown_node() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "foldr-rule \"here\" {\n    layout grid\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    assert!(app.rules.rules.is_empty(), "a refused file leaves no rules");
    let error = app
        .rule_error
        .as_deref()
        .expect("the typo is reported as a rule error");
    assert!(error.contains("unknown"), "{error}");
    assert!(error.contains("foldr-rule"), "{error}");
}
