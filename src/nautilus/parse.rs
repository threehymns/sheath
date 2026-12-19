use std::collections::HashMap;
use std::path::PathBuf;

use super::model::{Column, Item};

/// Percent-encodes one protocol token from raw bytes, so a tab or newline cannot forge a field.
pub(super) fn encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'/' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Reverses `encode` into the bytes it carried.
pub(super) fn decode_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high << 4 | low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(super) fn decode_text(text: &str) -> String {
    String::from_utf8_lossy(&decode_bytes(text)).into_owned()
}

pub(super) fn decode_path(text: &str) -> PathBuf {
    let bytes = decode_bytes(text);
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        PathBuf::from(OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// One line per item, in preorder: `extension TAB depth TAB name TAB label TAB sensitive TAB
/// provider TAB position TAB action`. The sensitive field is `0` for an item the extension
/// disabled; an older host leaves it out, and those items are enabled. The next two fields
/// identify the provider and item inside that provider; an older host leaves them out. The
/// action is the host's opaque identity for the exact offered item. Deeper lines belong to the
/// item before them.
pub(super) fn parse(text: &str) -> Vec<Item> {
    let mut flat = Vec::new();
    let mut index = 0;
    for line in text.lines() {
        let mut fields = line.splitn(8, '\t');
        let (Some(extension), Some(depth), Some(name), Some(label)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(depth) = depth.trim().parse::<usize>() else {
            continue;
        };
        let extension = decode_path(extension);
        let name_bytes = decode_bytes(name);
        let name = String::from_utf8_lossy(&name_bytes).into_owned();
        let label = label.trim();
        if extension.as_os_str().is_empty() || name_bytes.is_empty() || label.is_empty() {
            continue;
        }
        let sensitive = fields.next().is_none_or(|field| field.trim() != "0");
        let provider = fields
            .next()
            .and_then(|field| field.trim().parse().ok())
            .unwrap_or(0);
        let position = fields
            .next()
            .and_then(|field| field.trim().parse().ok())
            .unwrap_or(0);
        let token = fields.next().map(decode_text).unwrap_or_default();
        flat.push((
            depth,
            Item {
                extension,
                name,
                name_bytes,
                label: label.to_owned(),
                sensitive,
                script: None,
                script_stamp: None,
                index,
                provider,
                position,
                token,
                children: Vec::new(),
            },
        ));
        index += 1;
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(usize, Item)> = Vec::new();
    for (depth, mut item) in flat.into_iter().rev() {
        while stack.last().is_some_and(|(deeper, _)| *deeper > depth) {
            let (_, child) = stack.pop().expect("the stack is not empty");
            item.children.push(child);
        }
        if depth == 0 {
            roots.push(item);
        } else {
            stack.push((depth, item));
        }
    }
    roots.reverse();
    roots
}

/// `extension TAB name TAB label TAB attribute`, one per extension column.
pub(super) fn parse_columns(text: &str) -> Vec<Column> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let _extension = decode_path(fields.next()?);
            let name = decode_text(fields.next()?);
            let label = fields.next()?.trim();
            let attribute = decode_text(fields.next()?);
            if attribute.is_empty() {
                return None;
            }
            Some(Column {
                label: if label.is_empty() {
                    name.clone()
                } else {
                    label.to_owned()
                },
                name,
                attribute,
            })
        })
        .collect()
}

/// `path TAB attribute TAB value`, one per value an InfoProvider set.
pub(super) fn parse_attributes(text: &str) -> HashMap<PathBuf, HashMap<String, String>> {
    let mut values: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(path), Some(attribute), Some(value)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let path = decode_path(path);
        let attribute = decode_text(attribute);
        let value = value.trim();
        if path.as_os_str().is_empty() || attribute.is_empty() {
            continue;
        }
        values
            .entry(path)
            .or_default()
            .insert(attribute.to_owned(), value.to_owned());
    }
    values
}
