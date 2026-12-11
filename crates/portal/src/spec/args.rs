//! The command line a picker child is given, and the `%XX` encoding it and the portal's
//! report share: a label's colon, a glob's comma and a path that is not UTF-8 each survive
//! the trip as bytes rather than as separators.

use super::Request;
use std::path::{Path, PathBuf};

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
    if let Some(name) = &request.name_bytes {
        // A name that is not UTF-8 has no `--name` spelling the picker could keep: it travels
        // as its bytes, as a folder that is not UTF-8 does.
        args.push(format!(
            "--name-encoded={}",
            encode_bytes(&path_bytes(name))
        ));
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
    if let Some(path) = &request.filter_out {
        // As the start folder below: a report path that is not UTF-8 (a non-UTF-8
        // `TMPDIR`) travels as its bytes, so the picker can still write the report there.
        match path.to_str() {
            Some(text) => args.push(format!("--filter-out={text}")),
            None => args.push(format!(
                "--filter-out-encoded={}",
                encode_bytes(&path_bytes(path))
            )),
        }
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
pub(super) fn decode_field(text: &str) -> String {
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
pub(super) fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// A path from the bytes a portal option carries: `current_folder` is a NUL-terminated `ay`.
pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    bytes_path(bytes)
}

#[cfg(not(unix))]
pub(super) fn bytes_path(bytes: &[u8]) -> PathBuf {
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
