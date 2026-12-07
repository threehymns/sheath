//! The portal's vocabulary, translated into the picker's command line and back.
//!
//! Everything here is pure: a `FileChooser` request becomes the arguments of a `sheath --pick`
//! child, and that child's exit status and stdout become the portal's `Response` signal. The
//! D-Bus half of the crate lives in `service`, so these translations can be tested without a
//! bus and without a window.

use std::path::{Path, PathBuf};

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
    let name = if mode == Mode::Save {
        if options.name.trim().is_empty() {
            current_file
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            options.name.clone()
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

/// The picks a finished picker reported over the private report file: the filter index it
/// settled on, and the value it left each choice holding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The index in the request's filters the dialog closed on.
    pub filter: Option<usize>,
    /// The choices' answers, as the ids and values the results carry.
    pub choices: Vec<(String, String)>,
}

/// Reads the report a picker wrote: one `filter` line carrying the index it settled on, then a
/// `choice` line per choice carrying its id and value as `%XX`-encoded fields. A report that is
/// just an index, as a picker that only answered filters writes, is that index.
pub fn report(text: &str) -> Report {
    let mut report = Report::default();
    for line in text.lines() {
        if let Some(index) = line.strip_prefix("filter ") {
            report.filter = index.trim().parse().ok();
        } else if let Some(rest) = line.strip_prefix("choice ") {
            let Some((id, value)) = rest.split_once('\t') else {
                continue;
            };
            report.choices.push((decode_field(id), decode_field(value)));
        } else if let Ok(index) = line.trim().parse() {
            report.filter = Some(index);
        }
    }
    report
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

/// The globs a MIME type stands for, for the types a file picker is asked for in practice. A
/// parameter (`; charset=…`) is ignored, and a subtype wildcard covers the common formats of its
/// family, as the portal allows.
pub fn mime_globs(mime: &str) -> &'static [&'static str] {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "text/plain" => &["*.txt", "*.text"],
        "text/markdown" => &["*.md", "*.markdown"],
        "text/html" => &["*.html", "*.htm"],
        "text/csv" => &["*.csv"],
        "application/json" => &["*.json"],
        "application/xml" | "text/xml" => &["*.xml"],
        "application/yaml" | "text/yaml" => &["*.yaml", "*.yml"],
        "application/toml" => &["*.toml"],
        "text/calendar" => &["*.ics"],
        "text/vcard" => &["*.vcf"],
        "application/pdf" => &["*.pdf"],
        "application/rtf" => &["*.rtf"],
        "application/epub+zip" => &["*.epub"],
        "application/zip" => &["*.zip"],
        "application/x-tar" => &["*.tar"],
        "application/gzip" => &["*.gz", "*.tgz"],
        "application/x-7z-compressed" => &["*.7z"],
        "application/vnd.rar" | "application/x-rar-compressed" => &["*.rar"],
        "application/x-bzip2" => &["*.bz2"],
        "application/x-xz" => &["*.xz"],
        "application/msword" => &["*.doc"],
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => &["*.docx"],
        "application/vnd.ms-excel" => &["*.xls"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => &["*.xlsx"],
        "application/vnd.ms-powerpoint" => &["*.ppt"],
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => &["*.pptx"],
        "application/vnd.oasis.opendocument.text" => &["*.odt"],
        "application/vnd.oasis.opendocument.spreadsheet" => &["*.ods"],
        "application/vnd.oasis.opendocument.presentation" => &["*.odp"],
        "image/png" => &["*.png"],
        "image/jpeg" => &["*.jpg", "*.jpeg"],
        "image/gif" => &["*.gif"],
        "image/webp" => &["*.webp"],
        "image/svg+xml" => &["*.svg"],
        "image/bmp" => &["*.bmp"],
        "image/tiff" => &["*.tif", "*.tiff"],
        "image/avif" => &["*.avif"],
        "image/heic" => &["*.heic"],
        "audio/mpeg" => &["*.mp3"],
        "audio/wav" | "audio/x-wav" => &["*.wav"],
        "audio/flac" => &["*.flac"],
        "audio/ogg" => &["*.ogg", "*.oga"],
        "video/mp4" => &["*.mp4"],
        "video/webm" => &["*.webm"],
        "video/x-matroska" => &["*.mkv"],
        "video/quicktime" => &["*.mov"],
        "font/ttf" => &["*.ttf"],
        "font/otf" => &["*.otf"],
        "font/woff" => &["*.woff"],
        "font/woff2" => &["*.woff2"],
        "text/*" => &[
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
        ],
        "image/*" => &[
            "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.svg", "*.bmp", "*.tif", "*.tiff",
            "*.avif", "*.heic",
        ],
        "audio/*" => &["*.mp3", "*.wav", "*.flac", "*.ogg", "*.oga"],
        "video/*" => &["*.mp4", "*.webm", "*.mkv", "*.mov"],
        _ => &[],
    }
}

/// The command line for a picker child. Paths and names travel as arguments, so a request never
/// has to quote anything; NUL-separated output keeps every file name intact.
pub fn child_args(request: &Request) -> Vec<String> {
    let mut args = vec![
        format!("--pick={}", request.mode.flag()),
        "--print0".to_owned(),
    ];
    if request.multiple {
        args.push("--multiple".to_owned());
    }
    if !request.modal {
        // The frontend asked for a dialog that does not take its window's input, which only
        // this flag can say on a command line.
        args.push("--non-modal".to_owned());
    }
    // Every value travels inline (`--name=report.pdf`), so a title, a name or a path that
    // starts with `--` is the value of the option that named it and not a flag of the tooling
    // parser the picker shares its command line with.
    if !request.title.is_empty() {
        args.push(format!("--title={}", request.title));
    }
    if !request.parent_window.is_empty() {
        args.push(format!("--parent-window={}", request.parent_window));
    }
    if !request.name.is_empty() {
        args.push(format!("--name={}", request.name));
    }
    for filter in &request.filters {
        // Encoded, so a label's own colon and a glob's comma reach the picker unchanged.
        let globs: Vec<String> = filter.globs.iter().map(|glob| encode_field(glob)).collect();
        args.push(format!(
            "--filter-encoded={}:{}",
            encode_field(&filter.label),
            globs.join(",")
        ));
    }
    // A choice is one argument: its id, label and current value, then each combo value as a
    // pair. Every field is encoded, so a label's own colon or a value's comma does not divide
    // it into another choice.
    for choice in &request.choices {
        let mut spec = format!(
            "{}:{}:{}",
            encode_field(&choice.id),
            encode_field(&choice.label),
            encode_field(&choice.selected)
        );
        for (id, label) in &choice.values {
            spec.push(',');
            spec.push_str(&format!("{}:{}", encode_field(id), encode_field(label)));
        }
        args.push(format!("--choice-encoded={spec}"));
    }
    if let Some(index) = request.current_filter {
        args.push(format!("--filter-current={index}"));
    }
    if let Some(label) = &request.accept_label {
        args.push(format!("--accept-label={label}"));
    }
    if let Some(path) = &request.filter_out
        && let Some(path) = path.to_str()
    {
        args.push(format!("--filter-out={path}"));
    }
    if let Some(start) = &request.start {
        // A folder the portal decoded from bytes need not be UTF-8; that one travels as its
        // bytes, so the picker opens the folder that was asked for rather than a replacement.
        match start.to_str() {
            Some(text) => args.push(format!("--in={text}")),
            None => args.push(format!("--in-encoded={}", encode_bytes(&path_bytes(start)))),
        }
    }
    args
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
    let mut saved = Vec::with_capacity(names.len());
    for name in names {
        let mut path = folder.join(name);
        let mut suffix = 0;
        while std::fs::symlink_metadata(&path).is_ok() || saved.contains(&path) {
            suffix += 1;
            if suffix > 9999 {
                return Err(format!("couldn’t find a free name for {}", name.display()));
            }
            path = folder.join(unique_name(name, suffix));
        }
        saved.push(path);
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

/// Text as a command-line field that survives a label's colon and a glob's comma.
pub fn encode_field(text: &str) -> String {
    let mut encoded = String::new();
    for character in text.chars() {
        if matches!(character, '%' | ':' | ',') {
            encoded.push_str(&format!("%{:02X}", character as u8));
        } else {
            encoded.push(character);
        }
    }
    encoded
}

/// A report field back from its `%XX` encoding: what the picker wrote for a choice id or value.
fn decode_field(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Bytes as `%XX` text, for a path that is not UTF-8 and so has no other argument form.
pub fn encode_bytes(bytes: &[u8]) -> String {
    let mut encoded = String::new();
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(unix)]
fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// A path from the bytes a portal option carries: `current_folder` is a NUL-terminated `ay`.
pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    bytes_path(bytes)
}

#[cfg(not(unix))]
fn bytes_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// A `file://` URI for a path, the form the portal returns.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path_bytes(path) {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(byte as char)
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

#[cfg(test)]
mod tests {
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

        // A name of its own is the suggestion, and a folder of its own is where it starts.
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
        let filter = filter(
            "Pictures",
            &[
                (1, "image/*; charset=binary".to_owned()),
                (1, "application/vnd.oasis.opendocument.text".to_owned()),
            ],
        );
        assert!(filter.globs.contains(&"*.png".to_owned()));
        assert!(filter.globs.contains(&"*.jpeg".to_owned()));
        assert!(
            filter.globs.contains(&"*.odt".to_owned()),
            "an Office type gets a filter"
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
        // The two rows widen to the very same filter, so only the rows themselves say which
        // one the frontend named; the second is the one it meant.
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
            ],
            "every text name the app already knew stays, with calendar and vcard added"
        );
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
        assert!(
            args.contains(
                &"--choice-encoded=encoding:Encoding:latin1,utf8:Unicode (UTF-8),latin1:Western"
                    .to_owned()
            )
        );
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
}
