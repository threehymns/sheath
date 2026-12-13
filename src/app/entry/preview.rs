//! A row's preview: what its bytes say, and the text read of a file on a worker.

use super::PREVIEW_LIMIT;
use crate::vfs as fs;
use std::path::Path;

pub enum Preview {
    Text(String),
    Image,
    /// A file whose text preview is being read on a worker.
    Reading,
    /// A folder, with its number of entries once it has been counted. A folder on disk is
    /// counted on a worker, so the pane reads "Counting…" until the count lands.
    Folder(Option<usize>),
    TooLarge,
    Binary,
}

impl Preview {
    /// Whether this is a placeholder for a read still on a worker, rather than an answer.
    pub fn pending(&self) -> bool {
        matches!(self, Preview::Reading | Preview::Folder(None))
    }
}

/// The text preview of a file, read on a worker. A picture never reaches here: the row answers
/// [`Preview::Image`] and its bytes are decoded elsewhere.
pub fn read_preview(path: &Path) -> Option<Preview> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > PREVIEW_LIMIT {
        return Some(Preview::TooLarge);
    }
    let bytes = fs::read(path).ok()?;
    Some(preview_bytes(&bytes))
}

/// The preview a file's bytes make: text when they decode, otherwise a binary note. The full
/// text is returned; the callers bound what they read (`PREVIEW_LIMIT`), and the pane is the
/// one that shows only a first slice of it.
pub fn preview_bytes(bytes: &[u8]) -> Preview {
    if let Some(text) = utf16_bom_text(bytes) {
        return Preview::Text(text);
    }
    if bytes.contains(&0) {
        return Preview::Binary;
    }
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => Preview::Text(text),
        Err(_) => Preview::Binary,
    }
}

/// A UTF-16LE or BE text with a byte-order mark, decoded. Without a BOM these bytes are
/// indistinguishable from binary, so only a marked file is read this way. An unpaired surrogate
/// and a dangling odd byte each become one replacement character, the lossy reading a partly
/// broken UTF-16 file still deserves instead of no preview at all. A UTF-32 BOM is not this.
fn utf16_bom_text(bytes: &[u8]) -> Option<String> {
    let little = if bytes.starts_with(&[0xFF, 0xFE]) {
        if bytes.starts_with(&[0xFF, 0xFE, 0, 0]) {
            return None;
        }
        true
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        false
    } else {
        return None;
    };
    let rest = &bytes[2..];
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    let mut text = String::from_utf16_lossy(&units);
    if rest.len() % 2 == 1 {
        text.push('\u{fffd}');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        let mut bytes = if little {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            let pair = if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    }

    #[test]
    fn utf16le_with_a_bom_previews_as_text_not_binary() {
        let bytes = utf16("héllo preview\n", true);
        assert!(bytes.contains(&0), "UTF-16 ASCII is full of NUL bytes");
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "héllo preview\n"));
    }

    #[test]
    fn utf16be_with_a_bom_previews_as_text_not_binary() {
        let bytes = utf16("héllo preview\n", false);
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "héllo preview\n"));
    }

    #[test]
    fn a_dangling_odd_byte_in_utf16_becomes_a_replacement_character() {
        let mut bytes = utf16("hi", true);
        bytes.push(0x41);
        assert!(matches!(preview_bytes(&bytes), Preview::Text(text) if text == "hi\u{fffd}"));
    }

    #[test]
    fn plain_text_and_binary_are_unchanged() {
        assert!(matches!(preview_bytes(b"hello\n"), Preview::Text(text) if text == "hello\n"));
        assert!(matches!(preview_bytes(b"a\0b"), Preview::Binary));
        assert!(matches!(
            preview_bytes(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]),
            Preview::Binary
        ));
    }
}
