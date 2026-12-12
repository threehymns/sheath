//! The footer's completion: the names a typed prefix offers, the keys that take one, and the
//! text a folder's completion leaves for the next.

use super::support::{documents, markdown, request};
use crate::app::App;
use crate::app::pick::{Mode, Pick, Request};
use crate::tests::helpers::*;
use rune::{Key, KeyEvent, Mods, Runtime};
use std::fs;

fn type_text(rt: &mut Runtime<App>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
}

fn suggestions(rt: &Runtime<App>) -> Vec<String> {
    rt.state
        .pick
        .as_ref()
        .map(|pick| {
            pick.suggestions
                .iter()
                .map(|suggestion| suggestion.text.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn typing_a_prefix_offers_the_names_that_start_with_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt"],
        "the files that begin with what was typed"
    );
    assert!(
        rt.presented("pick-suggest-content").is_some(),
        "the names are on screen over the footer"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "file10.txt",
        "Tab takes the keyboard's name"
    );
    assert_eq!(rt.state.pick_answer(), [dir.path().join("file10.txt")]);
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "a file's name is the whole completion, so the panel closes"
    );
}

#[test]
fn a_changed_folder_mtime_rereads_the_completion_listing() {
    use std::time::Duration;

    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert_eq!(suggestions(&rt), ["file10.txt", "file2.txt"]);
    // A new name lands and the folder's time moves past the cached one: the next rebuild
    // for the same prefix must read the folder afresh rather than filter the cached names.
    let before = fs::metadata(dir.path()).unwrap().modified().unwrap();
    fs::write(dir.path().join("file3.txt"), "three").unwrap();
    fs::File::open(dir.path())
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(before + Duration::from_secs(60)))
        .unwrap();

    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, "fil");
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt", "file3.txt"],
        "the changed folder is read afresh, so its new name completes too"
    );
}

#[test]
fn a_folder_completion_stays_open_for_the_names_inside_it() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("inner.txt"), "in").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "al");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        format!("alpha{}", std::path::MAIN_SEPARATOR),
        "a folder's completion keeps the separator"
    );
    assert_eq!(
        suggestions(&rt),
        [format!("alpha{}inner.txt", std::path::MAIN_SEPARATOR)],
        "and the panel shows what the folder holds"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        format!("alpha{}inner.txt", std::path::MAIN_SEPARATOR)
    );
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("alpha").join("inner.txt")]
    );
}

#[test]
fn a_typed_path_prefix_is_kept_in_the_completion() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "./al");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "./alpha/",
        "the completion keeps the prefix that was typed, not the path it resolved to"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, dir.path().join("alpha"));
}

#[test]
fn an_open_filter_drops_its_files_but_a_save_keeps_every_one() {
    let dir = fixture();
    let mut open = app(&dir);
    open.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(open);
    rt.frame(0.0);
    type_text(&mut rt, "fil");
    assert!(
        suggestions(&rt).is_empty(),
        "an Open cannot answer a file its filter leaves out"
    );

    let mut save = app(&dir);
    save.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(save);
    rt.frame(0.0);
    type_text(&mut rt, "fil");
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt"],
        "a Save may name a file the filter would not open"
    );
}

#[test]
fn a_folder_picker_completes_only_folders() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert!(
        suggestions(&rt).is_empty(),
        "a folder answer is no file, so no file is offered"
    );

    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, ".s");
    assert_eq!(
        suggestions(&rt),
        [format!(".secret{}", std::path::MAIN_SEPARATOR)],
        "a typed dot reaches a hidden folder, as a shell's completion does"
    );

    // With no name typed after a separator, the Show Hidden Files setting decides what the
    // folder offers.
    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, "./");
    assert_eq!(suggestions(&rt), ["./alpha/"]);
    rt.state.show_hidden = true;
    rt.frame(0.1);
    assert_eq!(
        suggestions(&rt),
        ["./.secret/", "./alpha/"],
        "showing hidden rows puts the hidden folder in the list"
    );
}

#[test]
fn a_plain_return_answers_while_a_chosen_name_is_taken() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "fil",
        "Return does not fill in a name the keyboard has not chosen"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "file10.txt",
        "Return takes the first name the arrow chose"
    );
}

#[test]
fn a_save_takes_an_exact_existing_name_over_the_filter_extension() {
    let dir = fixture();
    fs::write(dir.path().join("Makefile"), "all:\n").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![documents()],
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "Makefile");
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("Makefile")],
        "the file that is there, not Makefile.pdf"
    );

    rt.state.pick_name().text = "report".into();
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("report.pdf")],
        "a new name still takes the filter's extension"
    );
}

#[test]
fn a_folder_that_matched_without_case_still_comes_before_a_file() {
    let dir = fixture();
    // A name that folds differently from the fixture's `alpha`, so the test means the same on
    // a case-insensitive filesystem as on a case-sensitive one.
    fs::create_dir(dir.path().join("Albatross")).unwrap();
    fs::write(dir.path().join("alpine.txt"), "peak").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "al");
    assert_eq!(
        suggestions(&rt),
        [
            format!("alpha{}", std::path::MAIN_SEPARATOR),
            format!("Albatross{}", std::path::MAIN_SEPARATOR),
            "alpine.txt".to_owned(),
        ],
        "folders first, then the files, with an exact match before a folded one among equals"
    );
}

#[test]
fn a_lone_dot_dot_and_tilde_complete_the_folder_they_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "..");
    assert_eq!(
        suggestions(&rt),
        [format!("..{}", std::path::MAIN_SEPARATOR)],
        "the parent folder completes to the path whose contents follow"
    );

    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, "~");
    assert_eq!(
        suggestions(&rt),
        ["~/"],
        "a lone tilde completes the home folder"
    );
}

#[test]
fn an_absolute_path_completes_from_its_own_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let prefix = dir.path().to_string_lossy().into_owned();
    type_text(&mut rt, &format!("{prefix}/al"));
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        format!("{prefix}/alpha/"),
        "the absolute prefix is kept"
    );
}

#[test]
fn home_and_end_take_the_first_and_last_completion() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert_eq!(suggestions(&rt).len(), 2, "two names fit the typed prefix");

    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state
            .pick
            .as_ref()
            .map(|pick| pick.suggestion_highlight()),
        Some(Some(1)),
        "End is on the last name, not at the end of the typed text"
    );

    rt.key(KeyEvent {
        key: Key::Home,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state
            .pick
            .as_ref()
            .map(|pick| pick.suggestion_highlight()),
        Some(Some(0)),
        "Home is on the first name"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "file10.txt");
}

#[test]
fn escape_closes_the_panel_before_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "Escape closed the panel, not the dialog"
    );
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the panel is gone"
    );
    assert_eq!(
        rt.state.pick_name().text,
        "fil",
        "and the text it was completing is still there"
    );
}

#[test]
fn the_replace_question_puts_the_completion_panel_away() {
    let dir = fixture();
    fs::write(dir.path().join("report.pdf"), "old").unwrap();
    let mut req = request(Mode::Save, false);
    req.filters = vec![documents()];
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&req));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "report");
    assert!(
        !suggestions(&rt).is_empty(),
        "the panel is up over the footer before the question"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);

    let expected = dir.path().join("report.pdf");
    let pick = rt.state.pick.as_ref().expect("the dialog is still open");
    assert_eq!(pick.confirm.as_deref(), Some(expected.as_path()));
    assert!(
        !pick.suggestions_open(),
        "no panel floats over the replace question"
    );
}

#[test]
fn a_pointer_press_takes_the_name_it_lands_on() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    let [x, y, w, h] = rt
        .presented("pick-suggest-content")
        .expect("the panel is on screen")
        .0;
    assert!(
        w > 0.0 && h > 0.0,
        "the panel draws real rows, not an empty surface: {w} x {h}"
    );
    let [rx, ry, rw, rh] = rt
        .presented("pick-suggest-0")
        .expect("the first row is on screen")
        .0;
    assert!(
        rx >= x && ry >= y && rx + rw <= x + w && rh > 0.0,
        "the row is drawn inside the panel it floats in"
    );
    // The host's own press sequence moves first, then presses and releases; a panel that
    // unmounts between down and up would lose the name.
    rt.click("pick-suggest-0");
    assert_eq!(rt.state.pick_name().text, "file10.txt");
    assert!(rt.state.pick_name().focused);
}

#[test]
fn choosing_a_name_gives_the_field_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    // The panel's rows call this, and the field takes the keyboard back after a press.
    rt.state.choose_pick_suggestion(1);
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "file2.txt");
    assert!(
        rt.state.pick_name().focused,
        "the next letter belongs to the field, not the row that was pressed"
    );
    type_text(&mut rt, "x");
    assert_eq!(rt.state.pick_name().text, "file2.txtx");
}

#[test]
fn a_row_click_stops_completing_the_name_it_put_there() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    click(&mut rt, "f:notes.md");
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "notes.md");
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "a name the rows put in the field opens no completion panel"
    );
}
