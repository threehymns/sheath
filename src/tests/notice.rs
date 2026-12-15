use super::helpers::*;
use crate::config;
use crate::notice::{Notice, Notices, SECONDS};
use rune_kit::{ToastEvent, ToastPage, ToastTimer};
use std::fs;
use std::time::Duration;

/// A toast whose detail is the same everywhere, so two on the stack line up evenly.
fn toast(file: &'static str) -> Notice {
    Notice::new(
        file,
        "A toast".to_owned(),
        "The same detail, so the turns read evenly.".to_owned(),
        "report".to_owned(),
    )
}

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
        if app.store.poll().changed {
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

#[test]
fn closing_a_hovered_toast_keeps_the_survivor_paused_until_the_pointer_leaves() {
    let dir = fixture();
    let mut app = app(&dir);
    for file in ["first", "second"] {
        app.show_notice(Notice::new(
            file,
            "A toast".to_owned(),
            "The same detail, so the two are the same height.".to_owned(),
            "report".to_owned(),
        ));
    }
    let closed = app.notices.front().expect("two toasts are stacked").id;
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt
        .find("notice-second")
        .expect("the front toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "a resting pointer pauses both toasts"
    );
    let ToastTimer::Paused { left } = rt.state.notices.entries()[0].timer else {
        unreachable!("the toast is paused");
    };

    // The pointer has not moved, but the toast under it has closed: the kit collapses the
    // stack down to the survivor, which must not start the time it had left.
    rt.state.dismiss_notice(closed);
    rt.frame(0.01);
    assert_eq!(rt.state.notices.entries().len(), 1);
    assert_eq!(rt.state.notices.entries()[0].options.file, "first");
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Expanded,
        "the survivor stays under the pointer"
    );
    let ToastTimer::Paused { left: kept } = rt.state.notices.entries()[0].timer else {
        panic!("the survivor's time keeps waiting");
    };
    assert!(
        (kept - left).abs() < f64::EPSILON,
        "the survivor keeps the time it had: {left} -> {kept}"
    );

    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "a real leave resumes the survivor"
    );
}

#[test]
fn a_stack_that_emptied_and_left_the_screen_forgets_the_hover() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "first",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    let closed = app.notices.front().expect("the toast is on the stack").id;
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-first").expect("the toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);

    // The last toast closes under the pointer and the empty stack leaves the screen, where no
    // leave event can reach it. The next toasts are not under the pointer, so the closed stack
    // must not keep them paused.
    rt.state.dismiss_notice(closed);
    rt.frame(0.01);
    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    for file in ["second", "third"] {
        rt.state.show_notice(Notice::new(
            file,
            "A toast".to_owned(),
            "detail".to_owned(),
            "report".to_owned(),
        ));
    }
    rt.frame(0.01);
    let closed = rt.state.notices.front().expect("two toasts are stacked").id;
    rt.state.dismiss_notice(closed);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "the stale hover died with the stack, so the survivor runs"
    );
}

#[test]
fn a_toast_replacing_a_hovered_one_starts_paused() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "first",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    let closed = app.notices.front().expect("the toast is on the stack").id;
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-first").expect("the toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);

    // A reconciliation that drops the hovered toast and raises another in the same poll: no
    // frame builds in between, so the region never leaves the pointer and no new hover change
    // arrives. The replacement still starts with its time waiting.
    rt.state.dismiss_notice(closed);
    rt.state.show_notice(Notice::new(
        "second",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    assert_eq!(rt.state.notices.entries().len(), 1);
    assert_eq!(rt.state.notices.entries()[0].options.file, "second");
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Expanded,
        "the replacement is under the pointer"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "so it starts paused"
    );
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "and stays paused while the pointer rests"
    );

    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "a real leave starts it"
    );
}

#[test]
fn a_toast_that_mounts_under_a_still_pointer_starts_paused() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "first",
        "A toast".to_owned(),
        "The same detail, so the second lands in the same place.".to_owned(),
        "report".to_owned(),
    ));
    let closed = app.notices.front().expect("the toast is on the stack").id;
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-first").expect("the toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);

    // The stack empties and then a toast mounts where the pointer never moved: the region is
    // new, so only Rune's own hover detection can pause it.
    rt.state.dismiss_notice(closed);
    rt.frame(0.01);
    rt.state.show_notice(Notice::new(
        "second",
        "A toast".to_owned(),
        "The same detail, so the second lands in the same place.".to_owned(),
        "report".to_owned(),
    ));
    rt.invalidate();
    rt.frame(0.01);
    // Let the toast finish entering, then check the pointer rests on it.
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    let (rect, _) = rt
        .presented("notice-second")
        .expect("the toast is on screen again");
    assert!(
        y >= rect[1] && y <= rect[1] + rect[3],
        "the still pointer is over the new toast: {rect:?} at {y}"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "a toast that mounts under the pointer starts paused"
    );

    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "a real leave starts it"
    );
}

#[test]
fn a_toast_raised_after_the_pointer_left_the_window_runs() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(Notice::new(
        "first",
        "A toast".to_owned(),
        "The same detail, so the second lands in the same place.".to_owned(),
        "report".to_owned(),
    ));
    let closed = app.notices.front().expect("the toast is on the stack").id;
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-first").expect("the toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);
    rt.state.dismiss_notice(closed);
    rt.frame(0.01);

    // The pointer leaves the window while the stack is empty: no move follows, only the
    // window's own hover change, which has to forget the point it rested at.
    rt.pointer_leave();
    rt.frame(0.01);
    rt.state.show_notice(Notice::new(
        "second",
        "A toast".to_owned(),
        "The same detail, so the second lands in the same place.".to_owned(),
        "report".to_owned(),
    ));
    rt.invalidate();
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "the pointer left the window, so the new toast is not hovered"
    );
}

#[test]
fn a_toast_replaced_by_another_in_one_poll_stays_on_the_stack() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the broken settings raise one toast"
    );
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.store.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.1);
    assert!(rt.find("notice-config.kdl").is_some());

    // One poll's reconciliation drops the settings toast and raises the keybinds one: the
    // count stays at one, so only the identities say the stack changed. The replacement has
    // to slide in like any other toast, not land in place.
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    grid #true\n}\n",
    )
    .unwrap();
    fs::write(dir.path().join("keybinds.kdl"), "keybinds { rename \"f5\"").unwrap();

    let before = rt
        .state
        .notices
        .front()
        .expect("a toast is on the stack")
        .id;
    let mut replaced = None;
    let mut emptied = false;
    for _ in 0..200 {
        rt.frame(1.0 / 60.0);
        let files: Vec<&str> = rt
            .state
            .notices
            .entries()
            .iter()
            .map(|entry| entry.options.file)
            .collect();
        emptied |= files.is_empty();
        if files == [config::KEYBINDS] {
            replaced = rt.state.notices.front().map(|entry| entry.id);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !emptied,
        "the two toasts have to trade places in one poll, without an empty stack between"
    );
    let replaced = replaced.expect("the keybinds toast replaced the settings one");
    assert_ne!(replaced, before, "the stack holds a new toast");
    assert!(rt.find("notice-keybinds.kdl").is_some());
}

#[test]
fn a_replacement_under_the_same_count_is_a_new_stack() {
    let dir = fixture();
    let mut app = app(&dir);
    for file in ["one", "two"] {
        app.show_notice(Notice::new(
            file,
            "A toast".to_owned(),
            "detail".to_owned(),
            "report".to_owned(),
        ));
    }
    let before: Vec<u64> = app.notices.entries().iter().map(|entry| entry.id).collect();
    let closed = app.notices.front().expect("two toasts are stacked").id;
    app.dismiss_notice(closed);
    app.show_notice(Notice::new(
        "three",
        "A toast".to_owned(),
        "detail".to_owned(),
        "report".to_owned(),
    ));
    assert_eq!(
        app.notices.entries().len(),
        before.len(),
        "the count alone says nothing changed"
    );
    assert!(
        !app.notices_are(&before),
        "the ordered identities say it did"
    );
}

#[test]
fn a_stack_that_grows_under_a_still_pointer_pauses_its_toasts() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(toast("first"));
    let mut rt = runtime(app);
    rt.frame(0.1);
    let [rx, ry, rw, _] = rt
        .presented("toast-region")
        .expect("the stack is on screen")
        .0;
    rt.pointer_move(rx + rw / 2.0, ry - 2.0);
    rt.frame(0.01);
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "above the stack, the toast counts down"
    );

    // A second toast grows the stack upward under the pointer, which never moved.
    rt.state.show_notice(toast("second"));
    rt.invalidate();
    for _ in 0..10 {
        rt.frame(0.01);
    }
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Expanded,
        "the stack grew under the pointer"
    );
    for entry in rt.state.notices.entries() {
        assert!(
            matches!(entry.timer, ToastTimer::Paused { .. }),
            "every toast waits under the pointer"
        );
    }
    let ToastTimer::Paused { left } = rt.state.notices.entries()[0].timer else {
        unreachable!("the toast is paused")
    };
    assert!(
        left < SECONDS as f64,
        "the pause keeps the time it had rather than starting it again: {left}"
    );
}

#[test]
fn a_stack_that_shrinks_out_from_under_a_still_pointer_resumes() {
    let dir = fixture();
    let mut app = app(&dir);
    for file in ["first", "second"] {
        app.show_notice(toast(file));
    }
    let mut rt = runtime(app);
    // No spring on the exit and no app poll asking for frames: the only wake left after the
    // shrink is the timer's own, asked for by the bounds change.
    rt.set_system_reduced_motion(true);
    rt.poll = None;
    rt.frame(0.1);
    let (x, y) = rt
        .find("notice-second")
        .expect("the front toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);
    let [fx, fy, fw, fh] = rt
        .presented("notice-first")
        .expect("the older toast expanded above the front one")
        .0;
    rt.pointer_move(fx + fw / 2.0, fy + fh / 2.0);
    rt.frame(0.01);
    let upper = rt.state.notices.entries()[0].id;
    assert_eq!(rt.state.notices.entries()[0].options.file, "first");
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "both toasts wait under the pointer"
    );

    // The toast under the pointer closes, and the survivor settles below it once the close's
    // slide ends: no hover event follows the bounds change, so the hover has to be settled
    // against the new rect.
    rt.state.dismiss_notice(upper);
    rt.invalidate();
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
        if rt.state.notices.stack() == rune_kit::ToastStackState::Collapsed {
            break;
        }
    }
    assert_eq!(rt.state.notices.entries().len(), 1);
    assert_eq!(rt.state.notices.entries()[0].options.file, "second");
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Collapsed,
        "the pointer is no longer on the survivor"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "a stack that shrank out from under the pointer counts its time again"
    );
    let due = rt
        .state
        .notices
        .next_due()
        .expect("the survivor is counting");
    let deadline = rt
        .wake_deadline()
        .expect("the resumed toast asks for its due frame");
    assert!(
        deadline <= due + 1.0,
        "the wake lands by the toast's due time: {deadline} > {due}"
    );
}

#[test]
fn a_bounds_change_does_not_lift_a_held_press() {
    let dir = fixture();
    let mut app = app(&dir);
    for file in ["first", "second"] {
        app.show_notice(toast(file));
    }
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt
        .find("notice-second")
        .expect("the front toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);
    rt.pointer_down(x, y);
    rt.frame(0.01);
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Held { left: false },
        "the press began on the stack"
    );

    // The toast above the pressed one closes: the stack shrinks under the press, which must
    // still hold the survivor's time.
    let upper = rt.state.notices.entries()[0].id;
    rt.state.dismiss_notice(upper);
    rt.invalidate();
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.notices.entries().len(), 1);
    assert_eq!(rt.state.notices.entries()[0].options.file, "second");
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Held { left: false },
        "a bounds change must not lift a held press"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "the press still keeps the survivor's time"
    );

    rt.pointer_up(x, y);
    rt.frame(0.01);
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Expanded,
        "letting go over the stack expands it again"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Paused { .. }
        ),
        "the pointer still rests on it"
    );

    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Collapsed,
        "leaving lets go of the stack"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "and the survivor counts again"
    );
}

#[test]
fn a_bounds_change_keeps_a_press_that_followed_the_pointer_outside() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(toast("probe"));
    app.notice_pointer(rune::PointerPress { x: 50.0, y: 50.0 });
    let _ = app.notice_rect([0.0, 0.0, 100.0, 100.0]);
    app.notice_press(true);
    app.notice_hover(false);
    assert_eq!(
        app.notices.stack(),
        rune_kit::ToastStackState::Held { left: true },
        "the press is still held after the pointer went outside"
    );

    let _ = app.notice_rect([200.0, 200.0, 100.0, 100.0]);
    assert_eq!(
        app.notices.stack(),
        rune_kit::ToastStackState::Held { left: true },
        "a bounds change must not lift the press"
    );
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Paused { .. }),
        "the held press still keeps the toast's time"
    );

    app.notice_press(false);
    assert_eq!(
        app.notices.stack(),
        rune_kit::ToastStackState::Collapsed,
        "releasing lets go of the stack"
    );
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Running { .. }),
        "and the toast counts again"
    );
}

#[test]
fn a_bounds_change_leaves_a_hidden_window_paused() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(toast("probe"));
    app.notice_pointer(rune::PointerPress { x: 50.0, y: 50.0 });
    let _ = app.notice_rect([0.0, 0.0, 100.0, 100.0]);
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Paused { .. }),
        "the pointer inside the bounds pauses the toast"
    );

    app.window_visibility(false);
    assert_eq!(app.notices.page(), ToastPage::Hidden);
    let _ = app.notice_rect([200.0, 200.0, 100.0, 100.0]);
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Paused { .. }),
        "bounds that move out from under the pointer do not resume a hidden window"
    );

    app.window_visibility(true);
    assert!(
        matches!(app.notices.entries()[0].timer, ToastTimer::Running { .. }),
        "showing the window counts again"
    );
}

#[test]
fn a_press_released_outside_lets_the_stack_go() {
    let dir = fixture();
    let mut app = app(&dir);
    app.show_notice(toast("probe"));
    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("notice-probe").expect("the toast is on screen");
    rt.pointer_move(x, y);
    rt.frame(0.01);
    rt.pointer_down(x, y);
    rt.frame(0.01);
    rt.pointer_move(5.0, 5.0);
    rt.frame(0.01);
    rt.pointer_up(5.0, 5.0);
    for _ in 0..5 {
        rt.frame(0.01);
    }
    assert_eq!(
        rt.state.notices.stack(),
        rune_kit::ToastStackState::Collapsed,
        "a release outside lets go of the stack"
    );
    assert!(
        matches!(
            rt.state.notices.entries()[0].timer,
            ToastTimer::Running { .. }
        ),
        "and the toast counts again"
    );
}
