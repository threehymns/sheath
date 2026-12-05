use super::helpers::*;
use crate::config;
use crate::notice::{Notice, Notices, SECONDS};
use rune_kit::{ToastEvent, ToastPage, ToastTimer};
use std::fs;

#[test]
fn a_notice_for_an_empty_section_waits_instead_of_fading() {
    let now = 0.0;
    let mut stack = Notices::default();
    let fading = Notice::new("config.kdl", "t".to_owned(), "d".to_owned(), "r".to_owned());
    stack.step(ToastEvent::Shown {
        key: fading.key(),
        secs: fading.secs(),
        options: fading,
        now,
    });
    let waiting = Notice::new(
        "drives",
        "Couldn’t list drives".to_owned(),
        "d".to_owned(),
        "d".to_owned(),
    )
    .sticky();
    assert_eq!(
        waiting.secs(),
        None,
        "a failure that leaves a section empty has no time of its own"
    );
    stack.step(ToastEvent::Shown {
        key: waiting.key(),
        secs: waiting.secs(),
        options: waiting,
        now,
    });

    stack.step(ToastEvent::Tick {
        now: now + SECONDS as f64 + 1.0,
    });
    let left: Vec<&str> = stack
        .entries()
        .iter()
        .map(|entry| entry.options.file)
        .collect();
    assert_eq!(
        left,
        ["drives"],
        "an ordinary toast fades; a stuck section's notice stays"
    );
    assert_eq!(stack.entries()[0].timer, ToastTimer::Forever);
}

#[test]
fn a_hidden_window_pauses_a_toast() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "probe",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    assert!(matches!(
        app.notices.entries()[0].timer,
        ToastTimer::Running { .. }
    ));

    // Ten of its twenty seconds passed, then the window went away. None of the time it is away
    // counts: the toast keeps the ten seconds it had left on return.
    app.window_visibility(false);
    assert_eq!(app.notices.page(), ToastPage::Hidden);
    let ToastTimer::Paused { left } = app.notices.entries()[0].timer else {
        panic!("a hidden window pauses a toast");
    };
    assert!(
        (left - SECONDS as f64).abs() < 1.0,
        "the toast keeps the time it had: {left}"
    );

    let now = app.toast_now();
    app.notices.step(ToastEvent::Tick { now: now + 600.0 });
    assert_eq!(
        app.notices.entries().len(),
        1,
        "a hidden window does not eat a toast's reading time"
    );

    app.window_visibility(true);
    assert_eq!(app.notices.page(), ToastPage::Shown);
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Running { .. }),
        "showing the window starts the toast again"
    );
}

#[test]
fn hovering_or_pressing_the_stack_pauses_its_timers() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "probe",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-probe").expect("the toast is on screen");

    rt.pointer_move(x, y);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "a pointer resting on the stack holds its timers"
    );

    rt.pointer_down(x, y);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.stack(),
            rune_kit::ToastStackState::Held { left: false }
        ),
        "a press that began on the stack is held"
    );
    rt.pointer_up(x, y);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "the pointer still rests on the stack after the press lets go"
    );

    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "leaving the stack resumes its timers"
    );
}

#[test]
fn a_toast_shown_after_a_held_stack_emptied_starts_running() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "first",
        "First".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    app.notice_press(true);
    let id = app.notices.front().expect("the toast is on the stack").id;
    app.dismiss_notice(id);

    // A held stack with nothing in it has nothing to hold: the next toast counts its time.
    app.show_notice(Notice::new(
        "second",
        "Second".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Running { .. }),
        "a toast shown after the held stack emptied is not stuck paused"
    );
}

#[test]
fn only_the_three_newest_toasts_are_on_screen() {
    let dir = fixture();
    let mut app = app(&dir);
    for file in ["one", "two", "three", "four"] {
        app.show_notice(Notice::new(
            file,
            file.to_owned(),
            "detail".to_owned(),
            "report".to_owned(),
        ));
    }
    let mut rt = runtime(app);
    rt.frame(0.1);
    assert!(
        rt.find("notice-one").is_none(),
        "a fourth toast pushes the oldest out of the stack"
    );
    for file in ["two", "three", "four"] {
        assert!(
            rt.find(&format!("notice-{file}")).is_some(),
            "{file} is in the stack"
        );
    }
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
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the broken file raises one toast"
    );
    assert_eq!(app.notices.entries()[0].options.file, config::CONFIG);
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
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the refused rule raises one toast"
    );
    let notice = &app.notices.entries()[0].options;
    assert!(
        notice.detail.contains("layout"),
        "the toast names the property: {}",
        notice.detail
    );
    assert!(
        notice.report.contains("what this file holds"),
        "and Copy hands over the schema: {}",
        notice.report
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

    // The same toast shown again with no time left comes due on the next poll.
    let (key, options) = {
        let entry = &rt.state.notices.entries()[0];
        (entry.key.clone(), entry.options.clone())
    };
    let now = rt.state.toast_now();
    rt.state.notices.step(ToastEvent::Shown {
        key,
        options,
        secs: Some(0.0),
        now,
    });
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
    assert_eq!(app.notices.entries().len(), 1);

    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n",
    )
    .unwrap();
    app.store = config::Store::at(dir.path().to_path_buf());
    app.reload_rules();
    assert!(
        app.notices.entries().is_empty(),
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
        app.notices.entries().len(),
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
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the toast says which file it is"
    );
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
