//! The request and filter fixtures the picker tests share.

use crate::app::pick::{Filter, Mode, Request};

/// A request with only the parts the footer's state reads.
pub(super) fn request(mode: Mode, multiple: bool) -> Request {
    Request {
        mode,
        multiple,
        modal: true,
        print0: false,
        name: String::new(),
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
    }
}

pub(super) fn documents() -> Filter {
    Filter {
        label: "Documents".to_owned(),
        globs: vec!["*.pdf".to_owned()],
    }
}

pub(super) fn markdown() -> Filter {
    Filter {
        label: "Markdown".to_owned(),
        globs: vec!["*.md".to_owned()],
    }
}
