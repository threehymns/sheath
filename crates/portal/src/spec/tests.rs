mod perf;

use super::*;

fn open() -> Options {
    Options::default()
}

#[test]
fn a_plain_open_asks_the_picker_for_one_file() {
    let request = request(Method::OpenFile, &open(), "", "");
    assert_eq!(request.mode, Mode::Open);
    assert!(!request.multiple);
    assert_eq!(
        child_args(&request),
        ["--pick=open", "--print0"],
        "the picker is asked for a NUL-separated open"
    );
}

#[test]
fn a_directory_option_turns_an_open_into_a_folder_request() {
    let options = Options {
        directory: true,
        multiple: true,
        ..open()
    };
    let request = request(Method::OpenFile, &options, "", "");
    assert_eq!(request.mode, Mode::Folder);
    assert!(
        request.multiple,
        "several folders are chosen when the frontend accepts several"
    );
    let save = super::request(Method::SaveFiles, &options, "", "");
    assert!(
        !save.multiple,
        "a set of names is answered by one destination folder"
    );
}

#[test]
fn a_dialog_is_modal_unless_the_frontend_says_otherwise() {
    let modal = request(Method::OpenFile, &open(), "", "");
    assert!(
        modal.modal,
        "a request that says nothing about modality is modal"
    );
    let non_modal = request(
        Method::OpenFile,
        &Options {
            non_modal: true,
            ..open()
        },
        "",
        "",
    );
    assert!(!non_modal.modal);
}

#[test]
fn a_save_starts_at_the_current_file_when_the_frontend_names_one() {
    let options = Options {
        current_file: Some(PathBuf::from("/tmp/reports/q3.pdf")),
        ..open()
    };
    let save = request(Method::SaveFile, &options, "", "");
    assert_eq!(save.name, "q3.pdf", "the name the file already has");
    assert_eq!(save.start, Some(PathBuf::from("/tmp/reports")));

    let named = Options {
        name: "export.pdf".to_owned(),
        current_folder: Some(PathBuf::from("/tmp/out")),
        ..options
    };
    let save = request(Method::SaveFile, &named, "", "");
    assert_eq!(save.name, "export.pdf");
    assert_eq!(save.start, Some(PathBuf::from("/tmp/out")));

    let opened = request(
        Method::OpenFile,
        &Options {
            current_file: Some(PathBuf::from("/tmp/q3.pdf")),
            ..open()
        },
        "",
        "",
    );
    assert!(
        opened.name.is_empty() && opened.start.is_none(),
        "an open names no file and starts nowhere on a current file's account"
    );
}

#[test]
fn saving_carries_the_suggested_name_and_other_modes_do_not() {
    let options = Options {
        name: "report.pdf".to_owned(),
        ..open()
    };
    let save = request(Method::SaveFile, &options, "", "");
    assert_eq!(save_mode(&save), Mode::Save);
    assert!(child_args(&save).contains(&"--name=report.pdf".to_owned()));
    let opened = request(Method::OpenFile, &options, "", "");
    assert!(opened.name.is_empty());
    assert!(!child_args(&opened).contains(&"--name=report.pdf".to_owned()));
}

fn save_mode(request: &Request) -> Mode {
    request.mode
}

#[test]
fn filters_travel_encoded_as_label_colon_globs() {
    let options = Options {
        filters: vec![
            (
                "Documents".to_owned(),
                vec![(0, "*.pdf".to_owned()), (0, "*.txt".to_owned())],
            ),
            ("Any".to_owned(), vec![(0, "*".to_owned())]),
        ],
        ..open()
    };
    let request = request(Method::OpenFile, &options, "", "");
    assert_eq!(request.filters[0].label, "Documents");
    assert_eq!(
        child_args(&request)[2..4],
        [
            "--filter-encoded=Documents:*.pdf,*.txt",
            "--filter-encoded=Any:*"
        ]
    );
}

#[test]
fn a_dialog_keeps_the_title_and_parent_the_app_named() {
    let request = request(
        Method::SaveFile,
        &open(),
        " Export Report ",
        "x11:0x3a00007",
    );
    assert_eq!(
        child_args(&request),
        [
            "--pick=save",
            "--print0",
            "--title=Export Report",
            "--parent-window=x11:0x3a00007",
        ],
        "the child is told what to call itself and which window asked"
    );
}

#[test]
fn an_app_can_name_the_button_that_answers_the_dialog() {
    let options = Options {
        accept_label: " Import ".to_owned(),
        ..open()
    };
    let request = request(Method::OpenFile, &options, "", "");
    assert_eq!(request.accept_label.as_deref(), Some("Import"));
    assert!(
        child_args(&request).contains(&"--accept-label=Import".to_owned()),
        "the picker shows the app's own verb on the accept button"
    );
}

#[test]
fn a_mime_type_is_widened_to_its_globs_and_an_unknown_one_adds_nothing() {
    let filter = filter(
        "Images",
        &[
            (1, "image/png".to_owned()),
            (1, "image/jpeg".to_owned()),
            (1, "application/x-something".to_owned()),
            (0, "*.png".to_owned()),
        ],
    );
    assert_eq!(
        filter.globs,
        ["*.png", "*.jpg", "*.jpeg"],
        "the glob keeps its place and the duplicate is dropped"
    );
}

#[test]
fn a_mime_family_wildcard_and_parameters_still_name_globs() {
    let matched = filter(
        "Pictures",
        &[
            (1, "image/*; charset=binary".to_owned()),
            (1, "application/vnd.oasis.opendocument.text".to_owned()),
        ],
    );
    assert!(matched.globs.contains(&"*.png".to_owned()));
    assert!(matched.globs.contains(&"*.jpeg".to_owned()));
    assert!(
        matched.globs.contains(&"*.odt".to_owned()),
        "an Office type gets a filter"
    );

    let pictures = filter("Pictures", &[(1, "image/*".to_owned())]);
    assert!(
        pictures.globs.contains(&"*.ico".to_owned()),
        "a family wildcard covers the concrete types the table knows"
    );
    let text = filter("Text", &[(1, "text/*".to_owned())]);
    assert!(
        text.globs.contains(&"*.css".to_owned()),
        "and its own subtype family"
    );
}

#[test]
fn source_archive_and_font_types_get_the_extensions_their_files_have() {
    let source = filter(
        "Source",
        &[
            (1, "text/x-python".to_owned()),
            (1, "application/javascript".to_owned()),
            (1, "text/x-rust".to_owned()),
        ],
    );
    assert_eq!(source.globs, ["*.py", "*.js", "*.mjs", "*.cjs", "*.rs"]);

    let archives = filter(
        "Archives",
        &[
            (1, "application/x-gzip".to_owned()),
            (1, "application/zstd".to_owned()),
            (1, "application/x-iso9660-image".to_owned()),
        ],
    );
    assert_eq!(archives.globs, ["*.gz", "*.tgz", "*.zst", "*.iso"]);

    let pictures = filter(
        "Pictures",
        &[(1, "font/*".to_owned()), (1, "image/x-icon".to_owned())],
    );
    assert_eq!(
        pictures.globs,
        ["*.ttf", "*.otf", "*.woff", "*.woff2", "*.ico"],
        "a family wildcard covers the formats a picker is asked for"
    );

    let aliases = filter(
        "Aliases",
        &[
            (1, "application/x-zip-compressed".to_owned()),
            (1, "application/x-sh".to_owned()),
            (1, "image/jpg".to_owned()),
            (1, "application/ogg".to_owned()),
        ],
    );
    assert_eq!(
        aliases.globs,
        ["*.zip", "*.sh", "*.jpg", "*.jpeg", "*.ogg", "*.oga"],
        "the aliases frontends send stand for the same files"
    );
}

#[test]
fn a_current_filter_is_the_index_of_the_filter_it_names() {
    let options = Options {
        filters: vec![
            ("Images".to_owned(), vec![(1, "image/png".to_owned())]),
            ("Docs".to_owned(), vec![(0, "*.pdf".to_owned())]),
        ],
        current_filter: Some(("Docs".to_owned(), vec![(0, "*.pdf".to_owned())])),
        ..open()
    };
    let request = request(Method::SaveFile, &options, "", "");
    assert_eq!(request.current_filter, Some(1));
    assert!(
        child_args(&request).contains(&"--filter-current=1".to_owned()),
        "the picker starts on the filter the frontend asked for"
    );
}

#[test]
fn a_current_filter_keeps_its_own_index_among_the_filters_that_look_alike() {
    let options = Options {
        filters: vec![
            ("PNG".to_owned(), vec![(0, "*.png".to_owned())]),
            ("PNG".to_owned(), vec![(1, "image/png".to_owned())]),
        ],
        current_filter: Some(("PNG".to_owned(), vec![(1, "image/png".to_owned())])),
        ..open()
    };
    let request = request(Method::OpenFile, &options, "", "");
    assert_eq!(request.filters[0], request.filters[1]);
    assert_eq!(
        request.current_filter,
        Some(1),
        "the row the frontend sent, not the first row that looks like it"
    );
}

#[test]
fn a_filter_without_a_label_is_called_files() {
    assert_eq!(filter("  ", &[]).label, "Files");
}

#[test]
fn a_current_filter_sent_without_a_filters_list_is_the_only_filter() {
    let options = Options {
        current_filter: Some(("Docs".to_owned(), vec![(1, "application/pdf".to_owned())])),
        ..open()
    };
    let request = request(Method::SaveFile, &options, "", "");
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].label, "Docs");
    assert_eq!(request.filters[0].globs, ["*.pdf"]);
    assert_eq!(request.current_filter, Some(0));
    let args = child_args(&request);
    assert!(
        args.contains(&"--filter-encoded=Docs:*.pdf".to_owned()),
        "the filter it named is the one the dialog shows"
    );
    assert!(
        args.contains(&"--filter-current=0".to_owned()),
        "and the one it starts on"
    );
}

#[test]
fn a_text_family_filter_keeps_its_names_and_covers_calendar_and_vcard() {
    let filter = filter("Text", &[(1, "text/*".to_owned())]);
    assert_eq!(
        filter.globs,
        [
            "*.txt",
            "*.text",
            "*.md",
            "*.markdown",
            "*.csv",
            "*.html",
            "*.htm",
            "*.json",
            "*.xml",
            "*.yaml",
            "*.yml",
            "*.toml",
            "*.ics",
            "*.vcf",
            "*.css",
            "*.rtf",
        ],
        "every text name the app already knew stays, with calendar, vcard and style added"
    );
}

#[test]
fn the_json_types_name_their_own_extensions() {
    let plain = filter("JSON", &[(1, "application/json".to_owned())]);
    assert_eq!(plain.globs, ["*.json"]);

    let linked = filter("Linked data", &[(1, "application/ld+json".to_owned())]);
    assert_eq!(
        linked.globs,
        ["*.json", "*.jsonld"],
        "a linked-data request reaches the `.jsonld` files, and keeps `.json` first for a save"
    );
}

#[test]
fn xhtml_names_its_own_extensions_and_keeps_the_html_ones() {
    let xhtml = filter("XHTML", &[(1, "application/xhtml+xml".to_owned())]);
    assert_eq!(
        xhtml.globs,
        ["*.html", "*.htm", "*.xhtml", "*.xht"],
        "the HTML names stay first, so a save still adds `.html`"
    );

    let html = filter("HTML", &[(1, "text/html".to_owned())]);
    assert_eq!(html.globs, ["*.html", "*.htm"]);
}

#[test]
fn a_chosen_path_becomes_the_chose_response() {
    let answer = outcome(Some(0), b"/tmp/a.txt\0/tmp/b c.txt\0");
    assert_eq!(answer.response, CHOSE);
    assert_eq!(
        answer.paths,
        [PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b c.txt")]
    );
}

#[test]
fn a_newline_inside_a_name_stays_in_the_name() {
    assert_eq!(
        paths(b"/tmp/a\nb.txt\0/tmp/c.txt\0"),
        [PathBuf::from("/tmp/a\nb.txt"), PathBuf::from("/tmp/c.txt")]
    );
}

#[test]
fn save_files_asks_for_a_folder_and_keeps_each_name_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let options = Options {
        files: vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")],
        ..open()
    };
    let request = request(Method::SaveFiles, &options, "", "");
    assert_eq!(request.mode, Mode::Folder);
    assert_eq!(
        request.names,
        [PathBuf::from("a.txt"), PathBuf::from("b.txt")]
    );
    assert_eq!(
        save_files(dir.path(), &request.names).unwrap(),
        [dir.path().join("a.txt"), dir.path().join("b.txt")],
        "one destination per name, in the order that was asked"
    );
}

#[test]
fn save_files_refuses_a_name_that_could_leave_the_chosen_folder() {
    for name in ["", ".", "..", "/tmp/x", "a/b", "a/.", "a/..", "a/", "a\0b"] {
        assert!(
            validate_names(&[PathBuf::from(name)]).is_err(),
            "{name:?} names a path, not a file in the folder"
        );
    }
    assert!(save_files(Path::new("/tmp"), &[]).is_err());
}

#[test]
fn save_files_accepts_one_ordinary_name() {
    for name in ["report.txt", ".hidden"] {
        assert!(
            validate_names(&[PathBuf::from(name)]).is_ok(),
            "{name:?} is one file name"
        );
    }
}

#[test]
fn save_files_numbers_a_name_the_folder_already_holds() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"").unwrap();
    std::fs::write(dir.path().join("a (1).txt"), b"").unwrap();
    let saved = save_files(
        dir.path(),
        &[PathBuf::from("a.txt"), PathBuf::from("a.txt")],
    )
    .unwrap();
    assert_eq!(saved[0], dir.path().join("a (2).txt"));
    assert_eq!(saved[1], dir.path().join("a (3).txt"));
}

#[test]
fn save_files_numbers_many_duplicate_names_without_skipping() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<PathBuf> = std::iter::repeat_n(PathBuf::from("report.pdf"), 12).collect();
    let saved = save_files(dir.path(), &names).unwrap();
    assert_eq!(saved[0], dir.path().join("report.pdf"));
    assert_eq!(saved[1], dir.path().join("report (1).pdf"));
    assert_eq!(saved[11], dir.path().join("report (11).pdf"));
}

#[test]
fn save_files_interleaves_duplicate_names_and_their_numbered_twins() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<PathBuf> = vec![
        PathBuf::from("report.pdf"),
        PathBuf::from("report.pdf"),
        PathBuf::from("report (1).pdf"),
        PathBuf::from("report.pdf"),
    ];
    let saved = save_files(dir.path(), &names).unwrap();
    assert_eq!(
        saved,
        [
            dir.path().join("report.pdf"),
            dir.path().join("report (1).pdf"),
            dir.path().join("report (1) (1).pdf"),
            dir.path().join("report (2).pdf")
        ]
    );
}

#[test]
fn choices_travel_as_one_encoded_argument_each() {
    let options = Options {
        choices: vec![
            Choice {
                id: "encoding".to_owned(),
                label: "Encoding".to_owned(),
                values: vec![
                    ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                    ("latin1".to_owned(), "Western".to_owned()),
                ],
                selected: "latin1".to_owned(),
            },
            Choice {
                id: "reencode".to_owned(),
                label: "Reencode".to_owned(),
                values: Vec::new(),
                selected: "false".to_owned(),
            },
            Choice {
                id: "a:b".to_owned(),
                label: "A, B".to_owned(),
                values: Vec::new(),
                selected: String::new(),
            },
        ],
        ..open()
    };
    let asked = request(Method::OpenFile, &options, "", "");
    assert_eq!(asked.choices.len(), 3, "every choice reaches the picker");
    let args = child_args(&asked);
    assert!(args.contains(
        &"--choice-encoded=encoding:Encoding:latin1,utf8:Unicode (UTF-8),latin1:Western".to_owned()
    ));
    assert!(
        args.contains(&"--choice-encoded=reencode:Reencode:false".to_owned()),
        "a boolean choice carries no values"
    );
    assert!(
        args.contains(&"--choice-encoded=a%3Ab:A%2C B:".to_owned()),
        "an id's colon and a label's comma stay inside their fields"
    );
    assert!(
        request(Method::OpenFile, &Options::default(), "", "")
            .choices
            .is_empty(),
        "a request without choices reaches the picker with none"
    );
}

#[test]
fn a_report_carries_the_filter_and_every_choice_it_was_left_holding() {
    let parsed = report("filter 2\nchoice encoding\tutf8\nchoice a%20b\tx%09y\n");
    assert_eq!(parsed.filter, Some(2));
    assert_eq!(
        parsed.choices,
        [
            ("encoding".to_owned(), "utf8".to_owned()),
            ("a b".to_owned(), "x\ty".to_owned()),
        ],
        "an encoded field comes back as its own text"
    );
    assert_eq!(
        report("1").filter,
        Some(1),
        "a picker that only answered a filter writes just the index"
    );
    assert!(report("garbage").choices.is_empty());
}

#[test]
fn a_filter_label_with_a_colon_and_a_glob_with_a_comma_survive_the_command_line() {
    let options = Options {
        filters: vec![("Images: PNG".to_owned(), vec![(0, "a,b*.png".to_owned())])],
        ..open()
    };
    let args = child_args(&request(Method::OpenFile, &options, "", ""));
    assert_eq!(args[2], "--filter-encoded=Images%3A PNG:a%2Cb*.png");
}

#[cfg(unix)]
#[test]
fn a_start_folder_that_is_not_utf8_travels_as_its_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let options = Options {
        current_folder: Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\xff"))),
        ..open()
    };
    let args = child_args(&request(Method::OpenFile, &options, "", ""));
    assert!(
        args.contains(&"--in-encoded=/tmp/%FF".to_owned()),
        "the picker is given the bytes, not a replacement character"
    );
}

#[cfg(unix)]
#[test]
fn a_report_path_that_is_not_utf8_travels_as_its_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let mut request = request(Method::OpenFile, &open(), "", "");
    request.filter_out = Some(PathBuf::from(std::ffi::OsStr::from_bytes(
        b"/tmp/\xff-report",
    )));
    let args = child_args(&request);
    assert!(
        args.contains(&"--filter-out-encoded=/tmp/%FF-report".to_owned()),
        "the picker is given the report path's bytes, not a replacement: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg.starts_with("--filter-out=")),
        "and no lossy --filter-out travels beside it"
    );

    request.filter_out = Some(PathBuf::from("/tmp/report"));
    assert!(
        child_args(&request).contains(&"--filter-out=/tmp/report".to_owned()),
        "a UTF-8 report path keeps travelling as --filter-out, unchanged"
    );
}

#[test]
fn cancelling_and_failing_are_different_responses() {
    assert_eq!(
        outcome(None, b"").response,
        FAILED,
        "no exit code and no Close is a crash, not a cancel"
    );
    assert_eq!(outcome(Some(1), b"").response, CANCELLED);
    assert_eq!(outcome(Some(2), b"").response, FAILED);
    assert_eq!(
        outcome(Some(0), b"").response,
        CANCELLED,
        "a success status with no paths chose nothing"
    );
}

#[test]
fn a_uri_keeps_the_characters_a_uri_may_have_and_escapes_the_rest() {
    assert_eq!(file_uri(Path::new("/tmp/a b.txt")), "file:///tmp/a%20b.txt");
    assert_eq!(
        file_uri(Path::new("/tmp/naïve-1_2.tar.gz")),
        "file:///tmp/na%C3%AFve-1_2.tar.gz"
    );
}

#[cfg(unix)]
#[test]
fn a_current_file_name_that_is_not_utf8_keeps_its_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let options = Options {
        current_file: Some(PathBuf::from(std::ffi::OsStr::from_bytes(
            b"/tmp/reports/caf\xe9.pdf",
        ))),
        ..open()
    };
    let save = request(Method::SaveFile, &options, "", "");
    assert_eq!(
        save.name_bytes,
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"caf\xe9.pdf"))),
        "the name travels as the bytes the frontend gave"
    );
    assert!(
        save.name.is_empty(),
        "the picker reads the field text from the bytes, so no lossy copy is made here"
    );
    let args = child_args(&save);
    assert!(
        args.contains(&"--name-encoded=caf%E9.pdf".to_owned()),
        "the picker is handed the bytes: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg.starts_with("--name=")),
        "and no lossy --name travels beside them: {args:?}"
    );

    let text = Options {
        current_file: Some(PathBuf::from("/tmp/reports/q3.pdf")),
        ..open()
    };
    assert_eq!(
        request(Method::SaveFile, &text, "", "").name_bytes,
        None,
        "a UTF-8 name keeps travelling as --name, unchanged"
    );
}
