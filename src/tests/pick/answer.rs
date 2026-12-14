//! What each mode answers, before the footer shows it.

use super::support::{documents, encoding, markdown, reencode, request};
use crate::app::pick::{Mode, Pick, Request};
use crate::tests::helpers::*;
use rune::Tx;

#[test]
fn an_open_answer_is_the_rows_it_would_print_and_nothing_else() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    app.select_id("f:notes.md");
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);

    app.select_id("f:alpha");
    assert!(
        app.pick_answer().is_empty(),
        "a folder is focused, but Return steps into it rather than printing it"
    );
}

#[test]
fn a_row_the_filter_rejects_is_selected_but_not_answered() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));

    app.select_id("f:notes.md");
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);

    app.select_id("f:file2.txt");
    assert_eq!(app.selection_len(), 1, "the dimmed row still takes a click");
    assert!(
        app.pick_answer().is_empty(),
        "but the answer leaves it out, so the button stays off"
    );
}

#[test]
fn a_choice_starts_where_the_request_says_and_answers_with_its_value() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        choices: vec![encoding(), reencode()],
        ..request(Mode::Open, false)
    }));

    let pick = app.pick.as_ref().expect("a picker");
    assert_eq!(
        pick.choices[0].value(),
        "latin1",
        "the request's own start is the value the combo shows"
    );
    assert_eq!(
        pick.choices[1].value(),
        "true",
        "a check button starts from the request's true"
    );

    app.toggle_pick_choice(1);
    assert_eq!(
        app.pick.as_ref().unwrap().choices[1].value(),
        "false",
        "and flips to the protocol's false"
    );

    app.select_id("f:notes.md");
    let report = dir.path().join("report");
    app.pick.as_mut().unwrap().filter_out = Some(report.clone());
    app.ask_accept();
    let _status = super::status_lock();
    let mut tx = Tx::default();
    app.land_pick(&mut tx);
    assert_eq!(
        std::fs::read_to_string(report).unwrap(),
        "filter 0\nchoice encoding\tlatin1\nchoice reencode\tfalse\n",
        "the private report names every choice and the value it was left holding"
    );
}

#[test]
fn a_report_round_trips_the_choices_the_picker_was_given() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut odd = encoding();
    odd.id = "enc:oding %1".to_owned();
    odd.values = vec![("latin\t1".to_owned(), "Western".to_owned())];
    odd.selected = "latin\t1".to_owned();
    let mut check = reencode();
    check.id = "re encode\nnow".to_owned();
    app.pick = Some(Pick::new(&Request {
        choices: vec![odd, check],
        ..request(Mode::Open, false)
    }));

    app.select_id("f:notes.md");
    let report = dir.path().join("report");
    app.pick.as_mut().unwrap().filter_out = Some(report.clone());
    app.ask_accept();
    let _status = super::status_lock();
    let mut tx = Tx::default();
    app.land_pick(&mut tx);

    let written = std::fs::read_to_string(&report).unwrap();
    assert_eq!(
        written.lines().count(),
        3,
        "one line for the filter and one per choice, none split by an id: {written:?}"
    );
    let parsed = portal_backend::spec::report(&written);
    assert_eq!(parsed.filter, Some(0), "the filter index it settled on");
    assert_eq!(
        parsed.choices,
        [
            ("enc:oding %1".to_owned(), "latin\t1".to_owned()),
            ("re encode\nnow".to_owned(), "true".to_owned()),
        ],
        "the portal reads back exactly the ids and values the picker held"
    );
}

#[test]
fn a_choice_with_no_known_start_takes_the_first_value() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut unknown = encoding();
    unknown.selected = "neither".to_owned();
    app.pick = Some(Pick::new(&Request {
        choices: vec![unknown],
        ..request(Mode::Open, false)
    }));
    assert_eq!(
        app.pick.as_ref().unwrap().choices[0].value(),
        "utf8",
        "an initial value the request did not offer falls back to the first"
    );
}

#[test]
fn a_multi_answer_counts_only_the_files_it_would_print() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, true)));

    app.select_all();
    let folders = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .filter(|entry| entry.is_dir)
        .count();
    assert!(folders > 0, "the fixture has a folder to leave out");
    assert_eq!(
        app.pick_answer().len(),
        app.selection_len() - folders,
        "the count is the files, not every selected row"
    );
    assert!(
        app.pick_answer().iter().all(|path| !path.is_dir()),
        "no folder is ever part of an answer"
    );
}

#[test]
fn a_save_answer_needs_a_name_and_takes_the_filter_extension() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Save,
        filters: vec![documents()],
        ..request(Mode::Save, false)
    }));

    assert!(app.pick_answer().is_empty(), "no name answers nothing");
    app.pick_name().text = "  ".to_owned();
    assert!(app.pick_answer().is_empty(), "spaces are no name");

    app.pick_name().text = "report".to_owned();
    assert_eq!(app.pick_answer(), [dir.path().join("report.pdf")]);
}

#[test]
fn a_folder_answer_is_the_folder_chosen_or_the_one_on_screen() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));

    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "nothing chosen is the folder on screen"
    );

    app.select_id("f:alpha");
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("alpha")],
        "the folder a click chose is the answer"
    );
}

#[test]
fn a_folder_request_that_accepts_several_answers_every_folder_chosen() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("beta")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, true)));
    app.reload();
    app.settle_scan();

    app.select_all();
    app.sync_pick_name();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("alpha"), dir.path().join("beta")],
        "the folders chosen, in the list's order"
    );
    assert_eq!(
        app.pick_name().text,
        "alpha, beta",
        "the field lists the folders the answer holds"
    );

    app.select_id("f:notes.md");
    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "a file is no folder, so nothing chosen falls back to the folder on screen"
    );
}

#[test]
fn a_folder_whose_name_starts_with_a_space_is_answered_from_the_row_itself() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join(" spaced")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.reload();
    app.settle_scan();

    app.select_id("f: spaced");
    app.sync_pick_name();
    assert_eq!(
        app.pick_name().text,
        " spaced",
        "the name keeps its leading space"
    );
    assert_eq!(
        app.pick_answer(),
        [dir.path().join(" spaced")],
        "the row's own path, spaces and all"
    );
}

// Windows trims a trailing space from a folder name as it creates it, so the same test there
// would see a different name than the one it selected.
#[cfg(not(windows))]
#[test]
fn a_folder_whose_name_ends_with_a_space_is_answered_from_the_row_itself() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("spaced ")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.reload();
    app.settle_scan();

    app.select_id("f:spaced ");
    app.sync_pick_name();
    assert_eq!(
        app.pick_name().text,
        "spaced ",
        "the name keeps its trailing space"
    );
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("spaced ")],
        "the row's own path, trailing space and all"
    );
}

#[test]
fn a_save_answer_keeps_the_spaces_a_name_has() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));

    app.pick_name().text = " report.txt ".to_owned();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join(" report.txt ")],
        "only spaces name nothing; a name's own spaces are its own"
    );
    app.pick_name().text = "   ".to_owned();
    assert!(app.pick_answer().is_empty());
}

#[test]
fn the_all_files_row_is_the_filter_turned_off() {
    let dir = fixture();
    let mut app = app(&dir);
    let only_markdown = Request {
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    };
    let all = only_markdown.filters.len();
    app.pick = Some(Pick::new(&only_markdown));

    app.select_id("f:file2.txt");
    assert!(
        app.pick_answer().is_empty(),
        "the markdown filter rejects it"
    );

    app.choose_pick_filter(all);
    assert!(
        app.pick
            .as_ref()
            .is_some_and(|pick| pick.filter().is_none()),
        "the row past the filters is no filter at all"
    );
    assert_eq!(app.pick_answer(), [dir.path().join("file2.txt")]);
}

#[test]
fn an_open_answer_takes_the_name_put_in_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    app.pick_name().text = "notes.md".to_owned();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("notes.md")],
        "a bare name is looked for in the folder on screen"
    );

    app.pick_name().text = "alpha".to_owned();
    assert!(
        app.pick_answer().is_empty(),
        "a folder is entered, as a double click enters it"
    );

    app.pick_name().text = "nope.md".to_owned();
    assert!(
        app.pick_answer().is_empty(),
        "a name that is not there answers nothing"
    );
}

#[test]
fn an_open_answer_takes_a_path_outside_the_folder() {
    let dir = fixture();
    let elsewhere = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    let path = elsewhere.path().join("notes.md");
    app.pick_name().text = path.display().to_string();
    assert_eq!(app.pick_answer(), [path]);
}

#[test]
fn a_typed_name_obeys_the_filter_like_a_clicked_row() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));

    app.pick_name().text = "file2.txt".to_owned();
    assert!(
        app.pick_answer().is_empty(),
        "a faint file cannot be smuggled in by spelling it"
    );

    app.pick_name().text = "notes.md".to_owned();
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);
}

#[test]
fn a_save_answer_expands_the_home_shortcut() {
    // The real home folder is read here and the answer expands `~` against it
    // below; no parallel test may point HOME elsewhere in between.
    let _home = home_lock();
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let home = crate::app::home_dir().expect("the test has a home folder");

    app.pick_name().text = "~/report".to_owned();
    assert_eq!(
        app.pick_answer(),
        [home.join("report")],
        "a Save takes ~ as the other modes do"
    );
}

#[test]
fn a_save_answer_leaves_out_a_folder_and_a_missing_parent() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));

    app.pick_name().text = "alpha".to_owned();
    assert!(
        app.pick_answer().is_empty(),
        "an existing folder is entered, never saved over"
    );
    app.pick_name().text = "missing/report".to_owned();
    assert!(
        app.pick_answer().is_empty(),
        "the folder to save into must already be there"
    );
    app.pick_name().text = "report".to_owned();
    assert_eq!(app.pick_answer(), [dir.path().join("report")]);
}

#[test]
fn a_folder_answer_takes_the_folder_the_field_names() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));

    app.pick_name().text = "alpha".to_owned();
    assert_eq!(app.pick_answer(), [dir.path().join("alpha")]);

    app.pick_name().text = "file2.txt".to_owned();
    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "a file is no folder, so the one on screen is the answer"
    );
}

#[test]
fn a_save_answers_the_row_it_mirrors_wherever_its_folder_is() {
    let dir = fixture();
    let elsewhere = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));

    app.select_id("f:notes.md");
    app.sync_pick_name();
    // The rows are still the fixture's while the dialog stands somewhere else: the row names
    // its own path, not a name in the folder on screen.
    app.cwd = elsewhere.path().to_path_buf();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("notes.md")],
        "the selected file's own path, wherever it is"
    );
}

#[test]
fn a_typed_name_that_spells_the_mirror_is_the_typed_path() {
    let dir = fixture();
    let elsewhere = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));

    app.select_id("f:notes.md");
    app.sync_pick_name();
    app.cwd = elsewhere.path().to_path_buf();

    // Typing the selected row's name again is typing: the field is the user's even though the
    // text spells the mirror, so Accept answers the name in the folder on screen.
    app.pick_name().text = "notes.md".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(app.pick_answer(), [elsewhere.path().join("notes.md")]);
}

#[test]
fn a_typed_parent_step_is_resolved_before_it_is_answered() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.pick_name().text = "alpha/../notes.md".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("notes.md")],
        "the answer is the file the path spells, not a path that walks to it"
    );

    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    app.pick_name().text = "alpha/../report.md".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("report.md")],
        "a Save answers without the step through alpha either"
    );
    assert_eq!(
        app.pick_name().text,
        "alpha/../report.md",
        "the field keeps the text the user typed"
    );
}

#[test]
fn the_accept_button_counts_what_a_multi_choice_returns() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("beta")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Folder,
        multiple: true,
        ..request(Mode::Folder, true)
    }));
    app.listing.set_selection(
        ["f:alpha".to_owned(), "f:beta".to_owned()]
            .into_iter()
            .collect(),
    );
    assert_eq!(app.pick_answer().len(), 2);
    assert_eq!(
        app.pick_accept_label(2, false),
        "Select 2 Folders",
        "the button names the answer it hands over"
    );
    assert_eq!(
        app.pick_accept_label(2, true),
        "Replace",
        "a question the user is answering is the button's whole word"
    );

    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    app.select_all();
    assert_eq!(app.pick_answer().len(), 3);
    assert_eq!(app.pick_accept_label(3, false), "Open 3 Items");

    // The app that opened the dialog knows its own verb, and it wins over the count.
    app.pick.as_mut().unwrap().accept_label = Some("Import".to_owned());
    assert_eq!(app.pick_accept_label(3, false), "Import");
}

#[cfg(unix)]
#[test]
fn a_save_keeps_the_bytes_of_a_name_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let dir = fixture();
    let mut app = app(&dir);
    let name = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Save,
        name: name.to_string_lossy().into_owned(),
        name_bytes: Some(name.clone()),
        ..request(Mode::Save, false)
    }));

    assert_eq!(
        app.pick_answer(),
        [dir.path().join(&name)],
        "the field's lossy text is not the path Accept answers"
    );

    // A name typed over it is text, and answers as text: the bytes only stand for the name the
    // request gave.
    app.pick_name().text = "report.txt".to_owned();
    assert_eq!(app.pick_answer(), [dir.path().join("report.txt")]);
}

#[cfg(unix)]
#[test]
fn an_edit_takes_the_name_back_from_the_requests_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = fixture();
    let mut app = app(&dir);
    let name = std::path::PathBuf::from(OsStr::from_bytes(b"caf\xe9.txt"));
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Save,
        name: name.to_string_lossy().into_owned(),
        name_bytes: Some(name),
        ..request(Mode::Save, false)
    }));

    // Typing over it is an edit of the field, and from then on the text is the name; a request
    // nobody edited keeps the bytes it gave.
    app.pick.as_mut().unwrap().name.text.push('x');
    app.sync_pick_name();
    app.pick.as_mut().unwrap().name.text.pop();
    app.sync_pick_name();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("caf\u{fffd}.txt")],
        "the text the field spells is the name after an edit"
    );
}

#[test]
fn a_report_that_cannot_be_written_fails_the_picker() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        choices: vec![encoding()],
        ..request(Mode::Open, false)
    }));
    app.select_id("f:notes.md");
    // A folder that is not there leaves the report nowhere to go: the portal asked for it, so
    // the picker must not leave the success status behind for an answer whose choices are gone.
    app.pick.as_mut().unwrap().filter_out = Some(dir.path().join("gone").join("report"));
    app.ask_accept();
    let _status = super::status_lock();
    let mut tx = Tx::default();
    app.land_pick(&mut tx);
    assert_eq!(
        crate::app::pick::exit_status(),
        Some(crate::app::pick::FAILED)
    );
}
