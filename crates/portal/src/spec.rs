//! The portal's vocabulary, translated into the picker's command line and back.
//!
//! Everything here is pure: a `FileChooser` request becomes the arguments of a `sheath --pick`
//! child, and that child's exit status and stdout become the portal's `Response` signal. The
//! D-Bus half of the crate lives in `service`, so these translations can be tested without a
//! bus and without a window.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

mod args;
mod mime;
mod report;

use args::bytes_path;
pub use args::{child_args, encode_bytes, encode_field, file_uri, path_from_bytes};
pub use mime::mime_globs;
pub use report::{Report, report};

/// The FileChooser method a request arrived on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    OpenFile,
    SaveFile,
    SaveFiles,
}

/// What the picker should choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Open,
    Save,
    Folder,
}

impl Mode {
    /// The value of the picker's `--pick=` flag.
    pub fn flag(self) -> &'static str {
        match self {
            Mode::Open => "open",
            Mode::Save => "save",
            Mode::Folder => "folder",
        }
    }
}

/// One row of the portal's `filters` option: a label and the patterns it accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub label: String,
    pub globs: Vec<String>,
}

/// One of the portal's `choices`: a labelled combo box the dialog shows as a control of its own.
/// A choice with no values is the protocol's boolean special case, a check button whose answer
/// is `true` or `false`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The id the answer names this choice by.
    pub id: String,
    /// The label the control shows.
    pub label: String,
    /// The values a combo offers, each a value id and the label the dialog shows for it.
    pub values: Vec<(String, String)>,
    /// The value the frontend wants selected first; empty lets the dialog decide.
    pub selected: String,
}

/// The parts of a request that the picker needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// `directory`: the request wants a folder, not a file.
    pub directory: bool,
    /// `multiple`: the request accepts more than one file.
    pub multiple: bool,
    /// `modal=false`: the dialog should not take the input of the window that asked.
    pub non_modal: bool,
    /// `current_name`: the name the Save field starts with.
    pub name: String,
    /// `current_file`: the file a Save is saving over, already decoded from the path bytes.
    pub current_file: Option<PathBuf>,
    /// `filters`: labels with their `(type, value)` rows, 0 a glob and 1 a MIME type.
    pub filters: Vec<(String, Vec<(u32, String)>)>,
    /// `current_filter`: the filter the frontend wants the dialog to start on, as it sent it.
    pub current_filter: Option<(String, Vec<(u32, String)>)>,
    /// `accept_label`: the frontend's own label for the button that answers the dialog.
    pub accept_label: String,
    /// `current_folder`, already decoded from the path bytes.
    pub current_folder: Option<PathBuf>,
    /// `files`: the names a `SaveFiles` request asks for, in the order it answers them.
    pub files: Vec<PathBuf>,
    /// `choices`: the combo boxes and check buttons the frontend wants in the dialog.
    pub choices: Vec<Choice>,
}

/// The picker invocation for a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub mode: Mode,
    pub multiple: bool,
    /// Whether the dialog takes the input of the window that asked, which it does by default.
    pub modal: bool,
    pub name: String,
    /// The name's exact bytes when it is not UTF-8: the picker shows their lossy reading in the
    /// field and answers with these instead, so the file the frontend named is the file chosen.
    /// It is answered as the name it is, without the filter's extension a typed name would get:
    /// the request is naming the file it already has.
    pub name_bytes: Option<PathBuf>,
    pub filters: Vec<Filter>,
    /// The index in `filters` the dialog starts on, when the frontend named one.
    pub current_filter: Option<usize>,
    /// The file the picker writes the filter the user settled on to, for the portal's results.
    pub filter_out: Option<PathBuf>,
    /// The button label the frontend asked for, when it asked for one.
    pub accept_label: Option<String>,
    pub start: Option<PathBuf>,
    /// The title the requesting app gave the dialog. Empty means the mode's own title.
    pub title: String,
    /// The handle of the window that asked, in the form the portal passed it.
    pub parent_window: String,
    /// The names a `SaveFiles` request saves, one per answer; empty for the other methods.
    pub names: Vec<PathBuf>,
    /// The combo boxes and check buttons the dialog shows; empty for a request that named none.
    pub choices: Vec<Choice>,
}

/// The response a finished picker leaves for the portal, and the paths it chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// 0 chose something, 1 was cancelled, 2 failed for another reason.
    pub response: u32,
    pub paths: Vec<PathBuf>,
}

pub const CHOSE: u32 = 0;
pub const CANCELLED: u32 = 1;
pub const FAILED: u32 = 2;

/// The picker invocation for a method, the window that asked, and its options.
pub fn request(method: Method, options: &Options, title: &str, parent_window: &str) -> Request {
    let mode = match method {
        Method::OpenFile if options.directory => Mode::Folder,
        Method::OpenFile => Mode::Open,
        Method::SaveFile => Mode::Save,
        // A set of names is answered by one folder, each name joined onto it.
        Method::SaveFiles => Mode::Folder,
    };
    let mut filters: Vec<Filter> = options
        .filters
        .iter()
        .map(|(label, rows)| filter(label, rows))
        .collect();
    // A frontend can send a `current_filter` and no `filters` list at all. That filter is then
    // the only one the request offers, so it joins the list the dialog starts from.
    if filters.is_empty()
        && let Some((label, rows)) = &options.current_filter
    {
        filters.push(filter(label, rows));
    }
    // A frontend's `current_filter` is normally one of the filters it sent, and it wants that
    // filter's place in its own list: the untouched rows are matched first, because two rows
    // can widen to the same globs and only the row says which one the frontend meant. A filter
    // that arrived on its own is the first, and only, one; one that matches no row is looked
    // for by its parsed form, so a MIME row widened to globs still finds its filter.
    let current_filter = options.current_filter.as_ref().and_then(|wanted| {
        options
            .filters
            .iter()
            .position(|filter| filter == wanted)
            .or_else(|| {
                let wanted = filter(&wanted.0, &wanted.1);
                filters.iter().position(|filter| *filter == wanted)
            })
    });
    // A save dialog starts at the file it is saving over: the frontend's own name when it sent
    // one, otherwise the current file's name, in the folder that holds it.
    let current_file = (mode == Mode::Save)
        .then_some(options.current_file.as_deref())
        .flatten();
    let current_name = current_file.and_then(Path::file_name);
    let frontend_named = !options.name.trim().is_empty();
    // A basename that is not UTF-8 has no field text that spells it, but the picker can still
    // answer the file: its bytes travel as their own argument, and the picker reads the field's
    // text from them. An ordinary UTF-8 name keeps travelling as `--name`, unchanged.
    let name_bytes = current_name
        .filter(|name| !frontend_named && name.to_str().is_none())
        .map(|name| PathBuf::from(name.to_os_string()));
    let name = if mode == Mode::Save {
        if frontend_named {
            options.name.clone()
        } else if name_bytes.is_some() {
            // The picker derives the text from the bytes, so no lossy copy is made here.
            String::new()
        } else {
            current_name
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        }
    } else {
        String::new()
    };
    Request {
        mode,
        // A set of names is answered by one destination folder, while an open that names
        // several folders answers every folder chosen.
        multiple: options.multiple && method != Method::SaveFiles,
        modal: !options.non_modal,
        name,
        name_bytes,
        filters,
        current_filter,
        filter_out: None,
        accept_label: {
            let label = options.accept_label.trim();
            (!label.is_empty()).then(|| label.to_owned())
        },
        start: options
            .current_folder
            .clone()
            .or_else(|| current_file.and_then(Path::parent).map(Path::to_path_buf)),
        // A frontend names the dialog for its own task (“Open Image”, “Export Report”); the
        // picker uses the name rather than deciding one for every app on the desktop.
        title: title.trim().to_owned(),
        parent_window: parent_window.trim().to_owned(),
        names: if method == Method::SaveFiles {
            options.files.clone()
        } else {
            Vec::new()
        },
        choices: options.choices.clone(),
    }
}

/// A filter row list as the picker's dropdown shows it. Rows of MIME types are widened to the
/// globs this app can match; a MIME type it does not know adds nothing.
pub fn filter(label: &str, rows: &[(u32, String)]) -> Filter {
    let mut globs: Vec<String> = Vec::new();
    for (kind, value) in rows {
        // A row may restate a glob another row already gave, as a MIME type widened and then
        // listed again; the dropdown shows each pattern once.
        let listed: Vec<String> = match kind {
            0 => vec![value.clone()],
            _ => mime_globs(value)
                .iter()
                .map(|glob| (*glob).to_owned())
                .collect(),
        };
        for glob in listed {
            if !globs.contains(&glob) {
                globs.push(glob);
            }
        }
    }
    Filter {
        label: if label.trim().is_empty() {
            "Files".to_owned()
        } else {
            label.trim().to_owned()
        },
        globs,
    }
}

/// What a finished child means to the portal.
pub fn outcome(status: Option<i32>, stdout: &[u8]) -> Answer {
    match status {
        // No exit code and no `Close`: the picker was killed by a signal, which is a failure.
        // An explicit `Close` is handled before this, as a cancellation.
        None => Answer {
            response: FAILED,
            paths: Vec::new(),
        },
        Some(0) => {
            let paths = paths(stdout);
            if paths.is_empty() {
                Answer {
                    response: CANCELLED,
                    paths,
                }
            } else {
                Answer {
                    response: CHOSE,
                    paths,
                }
            }
        }
        Some(1) => Answer {
            response: CANCELLED,
            paths: Vec::new(),
        },
        Some(_) => Answer {
            response: FAILED,
            paths: Vec::new(),
        },
    }
}

/// The paths a picker printed, NUL-separated because the portal always asks for `--print0`; a
/// newline inside a name is part of that name, not a separator.
pub fn paths(stdout: &[u8]) -> Vec<PathBuf> {
    stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(bytes_path)
        .collect()
}

/// Checks that a `SaveFiles` request named files and that every name is one file name, not a
/// path that could leave the folder the user picks.
pub fn validate_names(names: &[PathBuf]) -> Result<(), String> {
    if names.is_empty() {
        return Err("a SaveFiles request named no files".to_owned());
    }
    for name in names {
        // The whole name compared with its final component: `report.txt` is one name, while
        // `a/.` ends in a folder component and so names more than a file inside the chosen one.
        let single = name.file_name() == Some(name.as_os_str());
        let bytes = name.as_os_str().as_encoded_bytes();
        let trailing_separator = bytes
            .last()
            .is_some_and(|byte| std::path::is_separator(*byte as char));
        if !single || trailing_separator || bytes.contains(&0) {
            return Err(format!(
                "{} is not a file name inside the chosen folder",
                name.display()
            ));
        }
    }
    Ok(())
}

/// The answer to a `SaveFiles` request: each requested name joined onto the folder the picker
/// chose, in the order the request gave them. A name the folder already holds is given a
/// numbered variant, as desktop save dialogs do, so a second answer never overwrites the first.
pub fn save_files(folder: &Path, names: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    validate_names(names)?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    // One listing of the folder answers every collision question: the names it holds, plus
    // each name handed out below, are the taken set. Asking the filesystem per name (and
    // scanning the names already handed out) made a request of N names cost N stats and
    // N²/2 comparisons, on the caller's executor, before the reply could go out.
    let mut taken: HashSet<OsString> = HashSet::new();
    let entries = std::fs::read_dir(folder)
        .map_err(|error| format!("couldn’t read {}: {error}", folder.display()))?;
    for entry in entries.flatten() {
        taken.insert(entry.file_name());
    }
    let mut saved = Vec::with_capacity(names.len());
    for name in names {
        let mut candidate = name.as_os_str().to_os_string();
        let mut suffix = 0;
        while taken.contains(&candidate) {
            suffix += 1;
            if suffix > 9999 {
                return Err(format!("couldn’t find a free name for {}", name.display()));
            }
            candidate = unique_name(name, suffix).into_os_string();
        }
        taken.insert(candidate.clone());
        saved.push(folder.join(&candidate));
    }
    Ok(saved)
}

/// `report.pdf` with a numbered suffix before its extension: `report (1).pdf`. The name is
/// treated as bytes, because a file name the app sent need not be UTF-8.
#[cfg(unix)]
fn unique_name(name: &Path, suffix: u32) -> PathBuf {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let bytes = name.as_os_str().as_bytes();
    let (stem, extension) = match bytes.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 && dot + 1 < bytes.len() => (&bytes[..dot], Some(&bytes[dot + 1..])),
        _ => (bytes, None),
    };
    let mut unique = stem.to_vec();
    unique.extend_from_slice(format!(" ({suffix})").as_bytes());
    if let Some(extension) = extension {
        unique.push(b'.');
        unique.extend_from_slice(extension);
    }
    PathBuf::from(OsString::from_vec(unique))
}

#[cfg(not(unix))]
fn unique_name(name: &Path, suffix: u32) -> PathBuf {
    let name = name.to_string_lossy();
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            PathBuf::from(format!("{stem} ({suffix}).{extension}"))
        }
        _ => PathBuf::from(format!("{name} ({suffix})")),
    }
}

#[cfg(test)]
mod tests;
