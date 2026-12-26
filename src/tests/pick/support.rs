//! The request and filter fixtures the picker tests share.

use crate::app::pick::{Choice, Filter, Mode, Request};

/// A request with every field at its default, for the given mode and multiple flag.
pub(super) fn request(mode: Mode, multiple: bool) -> Request {
    Request {
        mode,
        multiple,
        modal: true,
        print0: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
        choices: Vec::new(),
    }
}

/// The words of a command line, owned as the picker's parser reads them.
pub(super) fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

pub(super) fn documents() -> Filter {
    Filter::new("Documents", vec!["*.pdf".to_owned()])
}

pub(super) fn markdown() -> Filter {
    Filter::new("Markdown", vec!["*.md".to_owned()])
}

/// A combo choice, started on its second value.
pub(super) fn encoding() -> Choice {
    Choice {
        id: "encoding".to_owned(),
        label: "Encoding".to_owned(),
        values: vec![
            ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
            ("latin1".to_owned(), "Western".to_owned()),
        ],
        selected: "latin1".to_owned(),
    }
}

/// The protocol's boolean choice: a check button with no values.
pub(super) fn reencode() -> Choice {
    Choice {
        id: "reencode".to_owned(),
        label: "Reencode".to_owned(),
        values: Vec::new(),
        selected: "true".to_owned(),
    }
}
