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

/// The parts of a request that the picker needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// `directory`: the request wants a folder, not a file.
    pub directory: bool,
    /// `multiple`: the request accepts more than one file.
    pub multiple: bool,
    /// `current_name`: the name the Save field starts with.
    pub name: String,
    /// `filters`: labels with their `(type, value)` rows, 0 a glob and 1 a MIME type.
    pub filters: Vec<(String, Vec<(u32, String)>)>,
    /// `current_folder`, already decoded from the path bytes.
    pub current_folder: Option<PathBuf>,
    /// `files`: the names a `SaveFiles` request asks for, in the order it answers them.
    pub files: Vec<String>,
}

/// The picker invocation for a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub mode: Mode,
    pub multiple: bool,
    pub name: String,
    pub filters: Vec<Filter>,
    pub start: Option<PathBuf>,
    /// The title the requesting app gave the dialog. Empty means the mode's own title.
    pub title: String,
    /// The handle of the window that asked, in the form the portal passed it.
    pub parent_window: String,
    /// The names a `SaveFiles` request saves, one per answer; empty for the other methods.
    pub names: Vec<String>,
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
    let filters: Vec<Filter> = options
        .filters
        .iter()
        .map(|(label, rows)| filter(label, rows))
        .collect();
    Request {
        mode,
        // A folder request takes one folder whatever the frontend asked.
        multiple: options.multiple && mode != Mode::Folder,
        name: if mode == Mode::Save {
            options.name.clone()
        } else {
            String::new()
        },
        filters,
        start: options.current_folder.clone(),
        // A frontend names the dialog for its own task (“Open Image”, “Export Report”); the
        // picker uses the name rather than deciding one for every app on the desktop.
        title: title.trim().to_owned(),
        parent_window: parent_window.trim().to_owned(),
        names: if method == Method::SaveFiles {
            options.files.clone()
        } else {
            Vec::new()
        },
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

/// The globs a MIME type stands for, for the types a file picker is asked for in practice.
pub fn mime_globs(mime: &str) -> &'static [&'static str] {
    match mime {
        "text/plain" => &["*.txt", "*.text"],
        "text/markdown" => &["*.md", "*.markdown"],
        "text/html" => &["*.html", "*.htm"],
        "text/csv" => &["*.csv"],
        "application/json" => &["*.json"],
        "application/pdf" => &["*.pdf"],
        "application/zip" => &["*.zip"],
        "image/png" => &["*.png"],
        "image/jpeg" => &["*.jpg", "*.jpeg"],
        "image/gif" => &["*.gif"],
        "image/webp" => &["*.webp"],
        "image/svg+xml" => &["*.svg"],
        "audio/mpeg" => &["*.mp3"],
        "video/mp4" => &["*.mp4"],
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
    if !request.title.is_empty() {
        args.push("--title".to_owned());
        args.push(request.title.clone());
    }
    if !request.parent_window.is_empty() {
        args.push("--parent-window".to_owned());
        args.push(request.parent_window.clone());
    }
    if !request.name.is_empty() {
        args.push("--name".to_owned());
        args.push(request.name.clone());
    }
    for filter in &request.filters {
        // Encoded, so a label's own colon and a glob's comma reach the picker unchanged.
        args.push("--filter-encoded".to_owned());
        let globs: Vec<String> = filter.globs.iter().map(|glob| encode_field(glob)).collect();
        args.push(format!(
            "{}:{}",
            encode_field(&filter.label),
            globs.join(",")
        ));
    }
    if let Some(start) = &request.start {
        // A folder the portal decoded from bytes need not be UTF-8; that one travels as its
        // bytes, so the picker opens the folder that was asked for rather than a replacement.
        match start.to_str() {
            Some(text) => {
                args.push("--in".to_owned());
                args.push(text.to_owned());
            }
            None => {
                args.push("--in-encoded".to_owned());
                args.push(encode_bytes(&path_bytes(start)));
            }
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

/// The answer to a `SaveFiles` request: each requested name joined onto the folder the picker
/// chose, in the order the request gave them.
pub fn save_files(folder: &Path, names: &[String]) -> Vec<PathBuf> {
    names.iter().map(|name| folder.join(name)).collect()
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
            !request.multiple,
            "one folder is chosen, however many files the frontend would take"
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
        assert!(child_args(&save).contains(&"report.pdf".to_owned()));
        let opened = request(Method::OpenFile, &options, "", "");
        assert!(opened.name.is_empty());
        assert!(!child_args(&opened).contains(&"report.pdf".to_owned()));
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
            child_args(&request)[2..6],
            [
                "--filter-encoded",
                "Documents:*.pdf,*.txt",
                "--filter-encoded",
                "Any:*"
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
                "--title",
                "Export Report",
                "--parent-window",
                "x11:0x3a00007",
            ],
            "the child is told what to call itself and which window asked"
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
    fn a_filter_without_a_label_is_called_files() {
        assert_eq!(filter("  ", &[]).label, "Files");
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
        let options = Options {
            files: vec!["a.txt".to_owned(), "b.txt".to_owned()],
            ..open()
        };
        let request = request(Method::SaveFiles, &options, "", "");
        assert_eq!(request.mode, Mode::Folder);
        assert_eq!(request.names, ["a.txt", "b.txt"]);
        assert_eq!(
            save_files(Path::new("/tmp/out"), &request.names),
            [
                PathBuf::from("/tmp/out/a.txt"),
                PathBuf::from("/tmp/out/b.txt")
            ],
            "one destination per name, in the order that was asked"
        );
    }

    #[test]
    fn a_filter_label_with_a_colon_and_a_glob_with_a_comma_survive_the_command_line() {
        let options = Options {
            filters: vec![("Images: PNG".to_owned(), vec![(0, "a,b*.png".to_owned())])],
            ..open()
        };
        let args = child_args(&request(Method::OpenFile, &options, "", ""));
        assert_eq!(args[2..4], ["--filter-encoded", "Images%3A PNG:a%2Cb*.png"]);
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
            args.windows(2)
                .any(|pair| pair[0] == "--in-encoded" && pair[1] == "/tmp/%FF"),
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
