use super::helpers::*;
use crate::config;
use rune::time::Instant;
use std::fs;
use std::time::Duration;

#[test]
fn a_notice_for_an_empty_section_waits_instead_of_fading() {
    use crate::notice::Notice;
    use rune::time::Instant;
    use std::time::Duration;

    let mut fading = Notice::new("config.kdl", "t".to_owned(), "d".to_owned(), "r".to_owned());
    fading.shown = Instant::now() - Duration::from_secs(600);
    assert!(
        fading.expired(),
        "an ordinary toast fades after its reading time"
    );

    let mut waiting = Notice::new(
        "drives",
        "Couldn’t list drives".to_owned(),
        "d".to_owned(),
        "d".to_owned(),
    )
    .sticky();
    waiting.shown = Instant::now() - Duration::from_secs(600);
    assert!(
        !waiting.expired(),
        "a failure that leaves a section empty stays until it is fixed"
    );
}

#[test]
fn a_hidden_window_pauses_a_toast() {
    use crate::notice::Notice;

    let dir = fixture();
    let mut app = app(&dir);
    let mut notice = Notice::new(
        "probe",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    );
    notice.shown = Instant::now() - Duration::from_secs(10);
    app.notices.push(notice);

    // Ten of its twenty seconds passed, then the window went away for half a minute. None of
    // that half minute counts: the toast still has its ten seconds left on return.
    app.window_visibility(false);
    app.hidden_since = Some(Instant::now() - Duration::from_secs(30));
    app.window_visibility(true);
    assert!(
        !app.notices[0].expired(),
        "a minimized window does not eat a toast's reading time"
    );

    // A toast raised while the window was away begins its time now; the hidden stretch cannot
    // give it a future start and an extra twenty seconds.
    let fresh = Notice::new(
        "fresh",
        "Raised while hidden".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    );
    app.notices.push(fresh);
    app.hidden_since = Some(Instant::now() - Duration::from_secs(30));
    app.window_visibility(true);
    assert!(
        app.notices[1].shown <= Instant::now(),
        "a toast raised while hidden does not start in the future"
    );
}

#[test]
fn a_file_that_does_not_parse_names_its_place() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let store = config::Store::at(dir.path().to_path_buf());
    let problem = store
        .problem(config::CONFIG)
        .expect("the file does not parse");
    assert!(
        problem.detail.starts_with("line "),
        "the one line names the place: {}",
        problem.detail
    );
    assert!(
        problem
            .report
            .contains(&dir.path().join("config.kdl").display().to_string()),
        "the report names the file: {}",
        problem.report
    );
    assert!(
        problem.report.contains("what this file holds"),
        "the report says what the file is meant to be: {}",
        problem.report
    );
}

#[test]
fn the_broken_file_raises_a_toast_in_the_corner() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.notices.len(), 1, "the broken file raises one toast");
    assert_eq!(app.notices[0].file, config::CONFIG);
    let mut rt = runtime(app);
    rt.frame(0.1);
    assert!(
        rt.find("notice-config.kdl").is_some(),
        "the toast is on screen"
    );
}

#[test]
fn a_rule_the_schema_refuses_raises_a_toast_too() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"x\" {\n    match path=\"/w\"\n    layout sideways\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.notices.len(), 1, "the refused rule raises one toast");
    assert!(
        app.notices[0].detail.contains("layout"),
        "the toast names the property: {}",
        app.notices[0].detail
    );
    assert!(
        app.notices[0].report.contains("what this file holds"),
        "and Copy hands over the schema: {}",
        app.notices[0].report
    );
}

#[test]
fn an_expired_toast_leaves_on_its_slide() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.1);
    assert!(
        rt.find("notice-config.kdl").is_some(),
        "the toast is on screen"
    );

    rt.state.notices[0].shown = Instant::now() - Duration::from_secs(600);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.presented("notice-config.kdl").is_some(),
        "the toast leaves instead of vanishing, so its slide plays"
    );

    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("notice-config.kdl").is_none(),
        "and it is gone when the slide ends"
    );
}

#[test]
fn a_file_that_parses_again_takes_its_toast_away() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.notices.len(), 1);

    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n",
    )
    .unwrap();
    app.store = config::Store::at(dir.path().to_path_buf());
    app.reload_rules();
    assert!(
        app.notices.is_empty(),
        "the fixed file takes its toast away"
    );
}

#[test]
fn a_second_read_of_the_same_problem_does_not_stack_a_toast() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    app.reload_rules();
    app.reload_rules();
    assert_eq!(
        app.notices.len(),
        1,
        "one toast per file, however often it is read"
    );
}

#[test]
fn a_break_keeps_the_settings_the_file_last_gave() {
    let dir = fixture();
    let path = dir.path().join("config.kdl");
    fs::write(&path, "settings {\n    grid #true\n}\n").unwrap();
    let (mut app, _config) = app_in_config_dir(&dir);
    assert!(app.config.grid, "the file's grid setting is in force");

    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.store.watch(wake);
    fs::write(&path, "settings {\n    grid #true\n").unwrap();
    let mut reported = false;
    for _ in 0..100 {
        if app.store.poll() {
            reported = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(reported, "the watcher reported the change");
    app.apply_config();

    assert!(
        app.config.grid,
        "a break keeps the values the file last gave, not the defaults"
    );
    assert!(
        app.store.error(config::CONFIG).is_some(),
        "and the file is still reported as unreadable"
    );
    assert_eq!(app.notices.len(), 1, "the toast says which file it is");
}

#[test]
fn the_report_points_at_a_url_the_reader_can_fetch() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let store = config::Store::at(dir.path().to_path_buf());
    let report = &store
        .problem(config::CONFIG)
        .expect("the file does not parse")
        .report;
    assert!(
        report.contains("https://raw.githubusercontent.com/"),
        "the schema pointer has to be something the reader can open: {report}"
    );
    assert!(
        report.contains("section: Configuration"),
        "and say where inside it to look: {report}"
    );
}
