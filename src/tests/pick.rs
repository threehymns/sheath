//! The `--pick` command line, the decisions it makes about rows and names, and the answer the
//! footer draws its count and its disabled state from.

use super::helpers::*;
use crate::app::pick::{self, Filter, Mode, Pick, Request};
use rune::{Key, KeyEvent, Mods};
use std::path::PathBuf;

#[test]
fn a_command_line_without_pick_asks_for_the_browser() {
    assert!(pick::parse(&[]).unwrap().is_none());
    assert!(pick::parse(&["/tmp".to_owned()]).unwrap().is_none());
}

#[test]
fn a_bare_pick_opens_one_file_and_prints_it_by_line() {
    let request = pick::parse(&["--pick".to_owned()]).unwrap().unwrap();
    assert_eq!(request.mode, Mode::Open);
    assert!(!request.multiple);
    assert!(!request.print0);
}

#[test]
fn each_mode_has_a_word_and_no_other_word_is_one() {
    for (word, mode) in [
        ("open", Mode::Open),
        ("save", Mode::Save),
        ("folder", Mode::Folder),
    ] {
        let request = pick::parse(&[format!("--pick={word}")]).unwrap().unwrap();
        assert_eq!(request.mode, mode);
    }
    assert!(pick::parse(&["--pick=everything".to_owned()]).is_err());
}

#[test]
fn a_save_request_reads_its_name_its_filters_and_where_to_start() {
    let request = pick::parse(&[
        "--pick=save".to_owned(),
        "--name".to_owned(),
        "report.pdf".to_owned(),
        "--filter".to_owned(),
        "Documents:*.pdf,*.txt".to_owned(),
        "--filter".to_owned(),
        "*.md".to_owned(),
        "--in".to_owned(),
        "/tmp".to_owned(),
        "--multiple".to_owned(),
        "--print0".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.name, "report.pdf");
    assert_eq!(request.filters[0].label, "Documents");
    assert_eq!(request.filters[0].globs, ["*.pdf", "*.txt"]);
    assert_eq!(
        request.filters[1].label, "Files",
        "a filter with no label is the catch-all"
    );
    assert_eq!(request.start, Some(PathBuf::from("/tmp")));
    assert!(request.multiple);
    assert!(request.print0);
}

#[test]
fn a_title_and_parent_window_are_read_from_the_command_line() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--title".to_owned(),
        " Open Image ".to_owned(),
        "--parent-window".to_owned(),
        "x11:0x3a00007".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.title.as_deref(), Some("Open Image"));
    assert_eq!(request.parent_window.as_deref(), Some("x11:0x3a00007"));

    let plain = pick::parse(&["--pick".to_owned(), "--title".to_owned(), " ".to_owned()])
        .unwrap()
        .unwrap();
    assert!(
        plain.title.is_none(),
        "a title of spaces is no title at all"
    );
}

#[test]
fn a_flag_without_its_value_is_refused() {
    assert!(pick::parse(&["--pick".to_owned(), "--name".to_owned()]).is_err());
}

#[test]
fn a_glob_ignores_case_and_matches_across_dots() {
    assert!(pick::glob_matches("*.pdf", "Report.PDF"));
    assert!(pick::glob_matches("*.tar.gz", "backup.tar.gz"));
    assert!(pick::glob_matches("note?.txt", "notes.txt"));
    assert!(pick::glob_matches("*", "anything at all"));
    assert!(!pick::glob_matches("*.pdf", "report.pdf.txt"));
    assert!(!pick::glob_matches("note?.txt", "note10.txt"));
    assert!(!pick::glob_matches("*.md", "notes.txt"));
}

/// A request with only the parts the footer's state reads.
fn request(mode: Mode, multiple: bool) -> Request {
    Request {
        mode,
        multiple,
        print0: false,
        name: String::new(),
        filters: Vec::new(),
        start: None,
        title: None,
        parent_window: None,
    }
}

fn documents() -> Filter {
    Filter {
        label: "Documents".to_owned(),
        globs: vec!["*.pdf".to_owned()],
    }
}

fn markdown() -> Filter {
    Filter {
        label: "Markdown".to_owned(),
        globs: vec!["*.md".to_owned()],
    }
}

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
fn a_multi_answer_counts_only_the_files_it_would_print() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, true)));

    app.select_all();
    let folders = app
        .visible
        .iter()
        .filter(|&&index| app.entries[index].is_dir)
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
fn a_folder_answer_is_the_folder_on_screen_whatever_is_selected() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));

    app.select_id("f:alpha");
    assert_eq!(app.pick_answer(), [dir.path().to_path_buf()]);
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
fn the_field_fills_with_the_name_of_the_row_chosen() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "the bar shows the row a click chose"
    );
    assert_eq!(rt.state.pick_answer(), [dir.path().join("notes.md")]);

    rt.state.clear_selection();
    rt.frame(0.0);
    assert!(
        rt.state.pick_name().text.is_empty(),
        "a cleared selection leaves the field empty"
    );
}

#[test]
fn a_set_of_rows_is_listed_in_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_all();
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt, file10.txt, notes.md",
        "the names the choice returns, in the list's order"
    );
    assert_eq!(
        rt.state.pick_answer().len(),
        3,
        "the three files, not the folder"
    );
}

#[test]
fn a_set_of_rows_lists_the_names_the_choice_returns() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_all();
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt, file10.txt, notes.md",
        "the names the choice returns, in the list's order"
    );
    assert_eq!(
        rt.state.pick_answer().len(),
        3,
        "the three files, not the folder"
    );
}

#[test]
fn the_list_leaves_out_the_files_the_filter_does_not_answer() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        multiple: true,
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_all();
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "notes.md",
        "a file the filter leaves out is no part of the answer, so it is no name here"
    );
}

#[test]
fn a_name_typed_over_the_mirror_is_kept() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:file2.txt");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt",
        "a Save starts as the row it would overwrite"
    );

    rt.state.pick_name().text = "report".to_owned();
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert_eq!(
        rt.state.pick_name().text,
        "report",
        "the field is the user's after a keystroke"
    );
}

#[test]
fn a_folder_pick_mirrors_the_folder_chosen() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.select_id("f:alpha");
    rt.frame(0.0);
    assert_eq!(rt.state.pick_name().text, "alpha");
    assert_eq!(rt.state.pick_answer(), [dir.path().join("alpha")]);

    rt.state.select_id("f:notes.md");
    rt.frame(0.0);
    assert!(
        rt.state.pick_name().text.is_empty(),
        "a file is no folder name to mirror"
    );
}

#[test]
fn every_mode_draws_the_name_or_path_field() {
    for mode in [Mode::Open, Mode::Save, Mode::Folder] {
        let dir = fixture();
        let mut app = app(&dir);
        app.pick = Some(Pick::new(&request(mode, false)));
        let mut rt = runtime(app);
        rt.frame(0.0);
        assert!(
            rt.presented("pick-name").is_some(),
            "{mode:?} mode has no field"
        );
    }
}

#[test]
fn the_save_field_fills_the_footer_beside_the_buttons() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (field, _) = rt
        .presented("pick-name")
        .expect("the name field is on screen");
    let (cancel, _) = rt
        .presented("pick-cancel")
        .expect("the cancel button is on screen");
    assert!(
        field[2] > 400.0,
        "the field grows past the old 280pt measure: {}",
        field[2]
    );
    assert!(
        field[0] + field[2] <= cancel[0],
        "the field stops where the buttons start: {} + {} > {}",
        field[0],
        field[2],
        cancel[0]
    );
}

#[test]
fn a_picker_draws_no_handle_for_the_terminal_it_hides() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(rt.state.term.is_open(), "the remembered terminal is open");
    assert!(
        rt.find("terminal-grip").is_none(),
        "a picker draws no resize edge for a pane it does not show"
    );
}

#[test]
fn an_empty_answer_leaves_the_picker_open() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "a Save with no name accepts nothing and stays up"
    );
}

#[test]
fn a_save_over_a_file_already_there_asks_before_it_answers() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.frame(0.0);
    let existing = dir.path().join("notes.md");
    assert_eq!(
        rt.state.save_confirmation(&rt.state.pick_answer()),
        Some(existing.clone()),
        "a file that is there is the one Accept has to ask about"
    );

    click(&mut rt, "pick-accept");
    // A press is handled in the frame's input pass, so the accept lands in the next poll.
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.as_deref() == Some(existing.as_path())),
        "the first Accept only names the file"
    );
    assert!(
        rt.state.pick.is_some(),
        "the dialog stays up until the question is answered"
    );
    assert!(rt.presented("pick-confirm").is_some(), "the footer asks");
}

#[test]
fn another_name_takes_the_replace_question_back() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "notes.md".to_owned();
    rt.frame(0.0);
    click(&mut rt, "pick-accept");
    rt.frame(0.1);
    assert!(
        rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.confirm.is_some())
    );

    rt.state.pick_name().text = "report.md".to_owned();
    rt.invalidate();
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("report.md")],
        "the field names another file now"
    );
    assert!(
        rt.state.pick_replacing().is_none(),
        "the answer the question was about is gone, so the question is no longer asked"
    );
    assert!(
        rt.state
            .save_confirmation(&rt.state.pick_answer())
            .is_none(),
        "a name that is not there asks nothing"
    );
}

#[test]
fn the_filter_sheet_walks_and_picks_with_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![documents(), markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "pick-filter");
    assert!(
        rt.state.pick.as_ref().is_some_and(|pick| pick.menu),
        "the dropdown opened the sheet"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick.as_ref().map(|pick| pick.menu_at),
        Some(1),
        "Down walks the sheet instead of closing it"
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let pick = rt.state.pick.as_ref().expect("still a picker");
    assert!(!pick.menu, "Return closes the sheet");
    assert_eq!(pick.filter, 1, "Return picks the row it is on");
}

#[test]
fn entering_the_folder_the_field_names_clears_the_field() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.pick_name().text = "alpha".to_owned();
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);

    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "Return stepped into the folder the field named"
    );
    assert!(
        rt.state.pick_name().text.is_empty(),
        "the spent name is dropped, so the field mirrors the folder it opened"
    );
    assert!(
        rt.state.pick_answer().is_empty(),
        "and there is nothing left to accept in the folder it left"
    );
}

#[test]
fn a_save_name_takes_the_filter_extension_only_when_it_has_none() {
    let pdf = Filter {
        label: "Documents".to_owned(),
        globs: vec!["*.pdf".to_owned()],
    };
    assert_eq!(pick::save_name("report", Some(&pdf)), "report.pdf");
    assert_eq!(
        pick::save_name("report.txt", Some(&pdf)),
        "report.txt",
        "a name with an extension keeps it"
    );
    assert_eq!(pick::save_name("  ", Some(&pdf)), "");
    assert_eq!(
        pick::save_name("notes", None),
        "notes",
        "no filter means no extension to add"
    );
    let class = Filter {
        label: "Ranged".to_owned(),
        globs: vec!["*.[pP][dD][fF]".to_owned()],
    };
    assert_eq!(
        pick::save_name("report", Some(&class)),
        "report",
        "a glob with character classes names no one extension"
    );
}
