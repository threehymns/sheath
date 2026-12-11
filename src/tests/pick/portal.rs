//! The portal's request objects, as the picker reads them back: the command line a
//! `FileChooser` request becomes, and the bytes a name that is not UTF-8 keeps.

use crate::app::pick::{self, Mode};

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_portal_arguments_are_the_picker_arguments() {
    use portal_backend::spec;

    // The platform's own temp folder: a test that only passes where `/tmp` exists tests the
    // machine, not the picker.
    let start = std::env::temp_dir().join("a b");
    let filter_out = std::env::temp_dir().join("filter-index");
    let request = spec::Request {
        mode: spec::Mode::Save,
        multiple: false,
        modal: true,
        name: "report".to_owned(),
        name_bytes: None,
        filters: vec![spec::Filter {
            label: "Images: PNG".to_owned(),
            globs: vec!["a,b*.png".to_owned(), "*.jpg".to_owned()],
        }],
        current_filter: Some(0),
        filter_out: Some(filter_out.clone()),
        accept_label: Some("Import".to_owned()),
        start: Some(start.clone()),
        title: " Export Report ".to_owned(),
        parent_window: "x11:0x3a00007".to_owned(),
        names: Vec::new(),
        choices: vec![spec::Choice {
            id: "encoding".to_owned(),
            label: "Encoding".to_owned(),
            values: vec![
                ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                ("latin1".to_owned(), "Western".to_owned()),
            ],
            selected: "latin1".to_owned(),
        }],
    };
    let args = spec::child_args(&request);
    let parsed = pick::parse(&args).unwrap().unwrap();
    assert_eq!(parsed.mode, Mode::Save);
    assert_eq!(parsed.choices[0].id, "encoding");
    assert_eq!(parsed.choices[0].label, "Encoding");
    assert_eq!(
        parsed.choices[0].values[1],
        ("latin1".to_owned(), "Western".to_owned()),
        "a combo's value labels reach the dialog"
    );
    assert_eq!(parsed.choices[0].selected, "latin1");
    assert_eq!(parsed.name, "report");
    assert_eq!(parsed.filters[0].label, "Images: PNG");
    assert_eq!(parsed.filters[0].globs, ["a,b*.png", "*.jpg"]);
    assert_eq!(parsed.filter_current, Some(0));
    assert_eq!(parsed.filter_out, Some(filter_out));
    assert_eq!(parsed.accept_label.as_deref(), Some("Import"));
    assert_eq!(parsed.start, Some(start));
    assert_eq!(parsed.title.as_deref(), Some("Export Report"));
    assert_eq!(parsed.parent_window.as_deref(), Some("x11:0x3a00007"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_non_modal_request_tells_the_picker_so() {
    use portal_backend::spec;

    let request = spec::Request {
        mode: spec::Mode::Open,
        multiple: false,
        modal: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        current_filter: None,
        filter_out: None,
        accept_label: None,
        start: Some(std::env::temp_dir()),
        title: String::new(),
        parent_window: "x11:0x3a00007".to_owned(),
        names: Vec::new(),
        choices: Vec::new(),
    };
    let args = spec::child_args(&request);
    assert!(
        args.contains(&"--non-modal".to_owned()),
        "the flag is how a frontend's modal=false reaches the picker"
    );
    let parsed = pick::parse(&args).unwrap().unwrap();
    assert!(!parsed.modal, "and the dialog is not modal");
    assert_eq!(
        parsed.parent_window.as_deref(),
        Some("x11:0x3a00007"),
        "the window that asked still owns it, so it can be kept in front"
    );
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn a_name_that_is_not_utf8_round_trips_through_the_portal_arguments() {
    use portal_backend::spec;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;

    let name = OsString::from_vec(b"caf\xe9.txt".to_vec());
    let request = spec::Request {
        mode: spec::Mode::Save,
        multiple: false,
        modal: true,
        name: String::new(),
        name_bytes: Some(PathBuf::from(&name)),
        filters: Vec::new(),
        current_filter: None,
        filter_out: None,
        accept_label: None,
        start: Some(std::env::temp_dir()),
        title: String::new(),
        parent_window: String::new(),
        names: Vec::new(),
        choices: Vec::new(),
    };
    let parsed = pick::parse(&spec::child_args(&request)).unwrap().unwrap();
    assert_eq!(
        parsed.name_bytes,
        Some(PathBuf::from(name.clone())),
        "the picker gets the name's bytes back, not their replacement characters"
    );
    assert_eq!(
        parsed.name,
        name.to_string_lossy(),
        "and the field shows the reading those bytes have"
    );
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn a_non_utf8_current_file_reaches_the_save_answer() {
    use crate::app::pick::Pick;
    use crate::tests::helpers::*;
    use portal_backend::spec;
    use std::os::unix::ffi::OsStrExt;

    let dir = fixture();
    let mut app = app(&dir);
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    let options = spec::Options {
        current_file: Some(dir.path().join(name)),
        ..spec::Options::default()
    };
    let request = spec::request(spec::Method::SaveFile, &options, "", "");
    let parsed = pick::parse(&spec::child_args(&request)).unwrap().unwrap();
    app.pick = Some(Pick::new(&parsed));
    assert_eq!(
        app.pick_answer(),
        [dir.path().join(name)],
        "the whole chain keeps the bytes: current_file, the arguments, the picker, the answer"
    );
}
