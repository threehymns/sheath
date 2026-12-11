//! The command line, its globs, and the name a Save answers with.

use super::support::{documents, markdown, request};
use crate::app::pick::{self, Filter, Mode};
use std::path::PathBuf;

#[test]
fn a_request_start_that_has_gone_is_settled_on_a_folder_that_has_not() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    std::fs::create_dir_all(&nested).unwrap();

    let mut gone = request(Mode::Open, false);
    gone.start = Some(nested.join("gone").join("deeper"));
    assert_eq!(
        pick::settle_start(gone).start,
        Some(nested),
        "a window opens the nearest folder that is still there"
    );
}

#[test]
fn a_start_with_no_surviving_folder_still_opens_a_folder() {
    let mut gone = request(Mode::Open, false);
    gone.start = Some(PathBuf::new());
    let start = pick::settle_start(gone)
        .start
        .expect("the dialog always opens somewhere");
    assert!(
        start.is_dir(),
        "the fallback is a folder that is there: {}",
        start.display()
    );
}

#[test]
fn the_portals_mnemonic_marks_do_not_reach_the_button() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--accept-label".to_owned(),
        "_Save _As".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.accept_label.as_deref(), Some("Save As"));

    let doubled = pick::parse(&["--pick".to_owned(), "--accept-label=A__B".to_owned()])
        .unwrap()
        .unwrap();
    assert_eq!(
        doubled.accept_label.as_deref(),
        Some("A_B"),
        "`__` is one literal underscore"
    );

    let mark_only = pick::parse(&["--pick".to_owned(), "--accept-label=_".to_owned()])
        .unwrap()
        .unwrap();
    assert_eq!(
        mark_only.accept_label, None,
        "a label that is only a mark says nothing"
    );
}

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
    // The platform's own temp folder, not one that only exists on some machines.
    let start = std::env::temp_dir();
    let request = pick::parse(&[
        "--pick=save".to_owned(),
        "--name".to_owned(),
        "report.pdf".to_owned(),
        "--filter".to_owned(),
        "Documents:*.pdf,*.txt".to_owned(),
        "--filter".to_owned(),
        "*.md".to_owned(),
        "--in".to_owned(),
        start.display().to_string(),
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
    assert_eq!(request.start, Some(start));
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
fn picker_options_without_pick_are_refused_not_stripped() {
    for args in [
        vec!["--in".to_owned(), "/tmp".to_owned()],
        vec!["--multiple".to_owned()],
        vec!["--name=report.pdf".to_owned()],
        // A `--pick` spelled as an option's value is the value, not the flag: the
        // option before it is still an orphan.
        vec!["--name".to_owned(), "--pick".to_owned()],
    ] {
        let error = pick::parse(&args).unwrap_err();
        assert!(
            error.contains("needs --pick"),
            "{args:?} names the missing flag: {error}"
        );
    }
    // The same options with `--pick` later on the line are the dialog's, as they were
    // before: the folder is named before the dialog and still opens it there.
    let request = pick::parse(&[
        "--in".to_owned(),
        std::env::temp_dir().display().to_string(),
        "--pick".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert!(request.start.is_some());
}

#[test]
fn a_trailer_command_takes_exactly_its_words() {
    use crate::cli::{Trailer, classify_trailer};
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        classify_trailer(&words(&["portal", "install"])),
        Some(Ok(Trailer::Install))
    );
    assert_eq!(
        classify_trailer(&words(&["portal", "uninstall"])),
        Some(Ok(Trailer::Uninstall))
    );
    assert_eq!(
        classify_trailer(&words(&["--portal"])),
        Some(Ok(Trailer::Serve))
    );
    assert_eq!(
        classify_trailer(&words(&["--version"])),
        Some(Ok(Trailer::Version)),
        "standalone --version is answered before any window"
    );
    for args in [
        words(&["portal"]),
        words(&["portal", "install", "extra"]),
        words(&["portal", "bogus"]),
        words(&["--portal", "extra"]),
        words(&["--version", "extra"]),
    ] {
        assert_eq!(
            classify_trailer(&args),
            Some(Err(())),
            "trailing or missing words are a usage error: {args:?}"
        );
    }
    assert_eq!(
        classify_trailer(&words(&["/tmp"])),
        None,
        "a folder is no trailer"
    );
    assert_eq!(classify_trailer(&words(&["--pick"])), None);
    assert_eq!(classify_trailer(&[]), None);
}

#[test]
fn a_flag_without_its_value_is_refused() {
    assert!(pick::parse(&["--pick".to_owned(), "--name".to_owned()]).is_err());
}

#[test]
fn a_switch_given_a_value_is_refused() {
    for flag in [
        "--multiple=false",
        "--multiple=true",
        "--non-modal=false",
        "--print0=1",
    ] {
        let name = flag.split('=').next().unwrap_or(flag);
        let error = pick::parse(&["--pick".to_owned(), flag.to_owned()]).unwrap_err();
        assert_eq!(
            error,
            format!("{name} takes no value"),
            "`{flag}` is a switch spelled as though it were a value"
        );
    }
}

#[test]
fn a_filter_current_past_the_filters_lands_on_the_last_real_filter() {
    let mut request = request(Mode::Open, false);
    request.filters = vec![documents(), markdown()];
    request.filter_current = Some(99);
    let pick = pick::Pick::new(&request);
    assert_eq!(
        pick.filter, 1,
        "a stale index starts on the last filter, not the catch-all past them"
    );
    assert_eq!(
        pick.filter().map(|filter| filter.label.as_str()),
        Some("Markdown")
    );

    request.filter_current = Some(1);
    assert_eq!(
        pick::Pick::new(&request).filter,
        1,
        "an in-range index is kept"
    );

    request.filters.clear();
    request.filter_current = Some(99);
    let pick = pick::Pick::new(&request);
    assert_eq!(
        pick.filter, 0,
        "with no filters there is no filter to land on"
    );
    assert!(pick.filter().is_none());
}

#[test]
fn a_glob_ignores_case_and_matches_across_dots() {
    assert!(pick::glob_matches("*.pdf", "Report.PDF"));
    assert!(pick::glob_matches("*.tar.gz", "backup.tar.gz"));
    assert!(pick::glob_matches("note?.txt", "notes.txt"));
    assert!(pick::glob_matches("*", "anything at all"));
    assert!(
        pick::glob_matches("*", "*report.txt"),
        "a star is a wildcard even when the name starts with one"
    );
    assert!(!pick::glob_matches("*.pdf", "report.pdf.txt"));
    assert!(!pick::glob_matches("note?.txt", "note10.txt"));
    assert!(!pick::glob_matches("*.md", "notes.txt"));
    assert!(pick::glob_matches("*.[pP][dD][fF]", "report.PDF"));
    assert!(!pick::glob_matches("*.[pP][dD][fF]", "report.txt"));
    assert!(pick::glob_matches("[!a]*.txt", "notes.txt"));
    assert!(!pick::glob_matches("[!a]*.txt", "a notes.txt"));
}

#[test]
fn a_non_modal_request_says_the_dialog_lets_go() {
    let modal = pick::parse(&["--pick".to_owned()]).unwrap().unwrap();
    assert!(
        modal.modal,
        "a dialog is modal unless the caller says otherwise"
    );
    let non_modal = pick::parse(&["--pick".to_owned(), "--non-modal".to_owned()])
        .unwrap()
        .unwrap();
    assert!(!non_modal.modal);
}

#[test]
fn the_picker_arguments_are_kept_apart_from_runes_own() {
    // The platform's own temp folder: an `--in` only some machines have tests the machine.
    let start = std::env::temp_dir().display().to_string();
    let args: Vec<String> = [
        "--snap",
        "out.png",
        "--pick",
        "--title",
        "--help",
        "--in",
        start.as_str(),
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    let (picker, rune) = pick::split(&args);
    assert_eq!(
        rune.first().map(String::as_str),
        Some("--snap"),
        "a tooling flag before `--pick` stays Rune's"
    );
    assert!(
        picker.contains(&"--help".to_owned()),
        "a title of `--help` is the picker's value, not Rune's help"
    );
    assert!(
        !rune.contains(&"--help".to_owned()),
        "Rune is never handed the picker's value"
    );
    if !rune::tooling::Args::flags().is_empty() {
        assert_eq!(
            rune,
            ["--snap", "out.png"],
            "Rune keeps the word its flag reads"
        );
        assert_eq!(
            picker,
            ["--pick", "--title", "--help", "--in", start.as_str()]
        );
    }
}

#[test]
fn a_flag_no_one_reads_is_named() {
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<String>>()
    };
    assert_eq!(
        pick::unknown(&words(&["--bogus"])).as_deref(),
        Some("--bogus"),
        "a flag nothing reads is named"
    );
    assert_eq!(
        pick::unknown(&words(&["--mutilple", "--pick"])).as_deref(),
        Some("--mutilple"),
        "a misspelt picker option before `--pick` is named too"
    );
    assert_eq!(
        pick::unknown(&words(&["--bogus", "--pick"])).as_deref(),
        Some("--bogus"),
        "and so is a flag before the dialog is asked for"
    );
    assert!(
        pick::unknown(&words(&["--pick", "--bogus"])).is_none(),
        "after `--pick`, `parse` is the one that refuses it"
    );
    assert!(
        pick::unknown(&words(&["/tmp"])).is_none(),
        "a folder to open is not a flag"
    );
    assert!(
        pick::unknown(&words(&["--title", "--help"])).is_none(),
        "a picker value spelled like one of Rune's flags is a value"
    );
    if !rune::tooling::Args::flags().is_empty() {
        assert!(
            pick::unknown(&words(&["--snap", "out.png"])).is_none(),
            "Rune's own flag and the word it reads are not misspellings"
        );
    }
}

#[test]
fn runes_options_reach_rune_before_and_after_the_pick_flag() {
    if rune::tooling::Args::flags().is_empty() {
        return;
    }
    let cases: &[(&str, Option<&str>)] = &[
        ("--snap", Some("out.png")),
        ("--keys", None),
        ("--playground", None),
        ("--list-stories", None),
        ("--version", None),
        ("--help", None),
    ];
    for (word, value) in cases {
        let mut expected: Vec<String> = vec![(*word).to_owned()];
        if let Some(value) = value {
            expected.push((*value).to_owned());
        }

        let mut before: Vec<String> = expected.clone();
        before.push("--pick".to_owned());
        let (picker, rune) = pick::split(&before);
        assert_eq!(picker, ["--pick"], "{word} is not the picker's");
        assert_eq!(rune, expected, "{word} stays Rune's before `--pick`");

        let mut after: Vec<String> = vec!["--pick".to_owned()];
        after.extend(expected.iter().cloned());
        let (picker, rune) = pick::split(&after);
        assert_eq!(picker, ["--pick"]);
        assert_eq!(rune, expected, "{word} after `--pick` is still Rune's");
    }
}

#[test]
fn a_tooling_flag_after_the_pick_flag_is_still_runes() {
    if rune::tooling::Args::flags().is_empty() {
        return;
    }
    let start = std::env::temp_dir().display().to_string();
    let args: Vec<String> = ["--pick", "--in", start.as_str(), "--snap", "out.png"]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
    let (picker, rune) = pick::split(&args);
    assert_eq!(picker, ["--pick", "--in", start.as_str()]);
    assert_eq!(rune, ["--snap", "out.png"]);
}

#[test]
fn an_option_value_that_looks_like_a_picker_flag_stays_a_value() {
    let request = pick::parse(&[
        "--pick=save".to_owned(),
        "--name".to_owned(),
        "--pick=folder".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(
        request.mode,
        Mode::Save,
        "the value did not change the mode"
    );
    assert_eq!(request.name, "--pick=folder");
}

#[test]
fn an_encoded_choice_keeps_its_fields_and_values_apart() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--choice-encoded".to_owned(),
        "a%3Ab:A%2C B:latin1,utf8:Unicode (UTF-8),latin1:Western".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.choices[0].id, "a:b");
    assert_eq!(request.choices[0].label, "A, B");
    assert_eq!(
        request.choices[0].values,
        [
            ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
            ("latin1".to_owned(), "Western".to_owned()),
        ]
    );
    assert_eq!(request.choices[0].selected, "latin1");

    let boolean = pick::parse(&[
        "--pick".to_owned(),
        "--choice-encoded".to_owned(),
        "reencode:Reencode:true".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert!(
        boolean.choices[0].values.is_empty(),
        "no values is the protocol's boolean check button"
    );
    assert_eq!(boolean.choices[0].selected, "true");
    assert!(
        pick::parse(&[
            "--pick".to_owned(),
            "--choice-encoded".to_owned(),
            "no-label".to_owned(),
        ])
        .is_err(),
        "a choice without a label is refused"
    );
}

#[test]
fn a_choice_before_the_pick_flag_is_the_pickers_and_reads_its_value() {
    let args: Vec<String> = ["--choice-encoded", "--help", "--pick"]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
    let (picker, rune) = pick::split(&args);
    assert_eq!(
        picker,
        ["--choice-encoded", "--help", "--pick"],
        "the value spelled like Rune's flag stays with the picker"
    );
    assert!(
        rune.is_empty(),
        "Rune is never handed a choice's value as its help"
    );
}

#[test]
fn an_encoded_filter_keeps_its_colons_and_commas() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--filter-encoded".to_owned(),
        "Images%3A PNG:a%2Cb*.png".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.filters[0].label, "Images: PNG");
    assert_eq!(request.filters[0].globs, ["a,b*.png"]);
}

#[test]
fn a_relative_start_is_resolved_against_the_working_directory() {
    let request = pick::parse(&["--pick".to_owned(), "--in".to_owned(), "docs".to_owned()])
        .unwrap()
        .unwrap();
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(request.start, Some(cwd.join("docs")));
}

#[test]
fn an_inline_picker_value_leaves_the_word_after_it_to_rune() {
    if rune::tooling::Args::flags().is_empty() {
        return;
    }
    let start = std::env::temp_dir().display().to_string();
    let inline = format!("--in={start}");
    let args: Vec<String> = ["--pick", inline.as_str(), "--snap", "out.png"]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
    let (picker, rune) = pick::split(&args);
    assert_eq!(picker, ["--pick", inline.as_str()]);
    assert_eq!(
        rune,
        ["--snap", "out.png"],
        "a value already given inline reads no word of its own"
    );
}

#[test]
fn a_picker_option_before_the_pick_flag_is_still_the_pickers() {
    let start = std::env::temp_dir().display().to_string();
    let args: Vec<String> = ["--in", start.as_str(), "--pick", "--print0"]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
    let (picker, rune) = pick::split(&args);
    assert_eq!(
        picker,
        ["--in", start.as_str(), "--pick", "--print0"],
        "the folder is named before the dialog and still opens it there"
    );
    assert!(rune.is_empty(), "nothing here is Rune's");
}

#[cfg(unix)]
#[test]
fn an_encoded_start_keeps_the_folders_bytes() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let request = pick::parse(&[
        "--pick".to_owned(),
        "--in-encoded".to_owned(),
        "/tmp/%FF".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(
        request.start,
        Some(PathBuf::from(OsString::from_vec(b"/tmp/\xff".to_vec())))
    );
}

#[test]
fn a_save_name_keeps_its_spaces_and_only_spaces_are_no_name() {
    assert_eq!(
        pick::save_name(" report.pdf ", None),
        " report.pdf ",
        "a file name may begin or end with a space"
    );
    assert_eq!(pick::save_name("   ", Some(&documents())), "");
    assert_eq!(
        pick::save_name(" report", Some(&documents())),
        " report.pdf",
        "the space at the front survives the extension the filter adds"
    );
}

#[test]
fn a_save_name_drops_the_trailing_separator() {
    assert_eq!(pick::save_name("report/", Some(&documents())), "report.pdf");
    #[cfg(windows)]
    assert_eq!(pick::save_name("report\\", None), "report");
    #[cfg(not(windows))]
    assert_eq!(
        pick::save_name("report\\", None),
        "report\\",
        "a backslash is part of a Unix filename, not a separator"
    );
    assert_eq!(
        pick::save_name("/", None),
        "",
        "a bare separator is no name"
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

#[test]
fn an_encoded_filter_keeps_the_spaces_its_fields_carry() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--filter-encoded".to_owned(),
        "Files%20:*%20.txt".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(
        request.filters[0].label, "Files ",
        "an encoded field is its decoded text, spaces and all"
    );
    assert_eq!(request.filters[0].globs, ["* .txt"]);
}

#[test]
fn the_plain_filter_syntax_still_trims_its_fields() {
    let request = pick::parse(&[
        "--pick".to_owned(),
        "--filter".to_owned(),
        " Files : *.txt, *.md ".to_owned(),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(request.filters[0].label, "Files");
    assert_eq!(request.filters[0].globs, ["*.txt", "*.md"]);
}
