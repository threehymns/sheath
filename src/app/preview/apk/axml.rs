//! Android's binary XML: the manifest, an adaptive icon definition and a vector drawable all
//! arrive as a string pool followed by start and end element chunks. Only the tree and its typed
//! attributes are read here.

/// A parsed document. The root is the one top-level element.
pub(super) struct Document {
    pub(super) root: Node,
}

pub(super) struct Node {
    pub(super) name: String,
    pub(super) attrs: Vec<Attr>,
    pub(super) children: Vec<Node>,
}

pub(super) struct Attr {
    pub(super) name: String,
    pub(super) value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Str(String),
    Ref(u32),
    Int(i32),
    Float(f32),
    Other,
}

const XML: u16 = 0x0003;
const STRING_POOL: u16 = 0x0001;
const START_ELEMENT: u16 = 0x0102;
const END_ELEMENT: u16 = 0x0103;
const UTF8_FLAG: u32 = 0x100;

impl Node {
    pub(super) fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub(super) fn attr(&self, name: &str) -> Option<&Value> {
        self.attrs
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| &attr.value)
    }
}

impl Value {
    pub(super) fn reference(&self) -> Option<u32> {
        match self {
            Value::Ref(id) => Some(*id),
            _ => None,
        }
    }
}

pub(super) fn parse(bytes: &[u8]) -> Option<Document> {
    if u16_at(bytes, 0)? != XML {
        return None;
    }
    let end = (u32_at(bytes, 4)? as usize).min(bytes.len());
    let mut at = u16_at(bytes, 2)? as usize;
    let mut pool: Option<Pool> = None;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    while at.checked_add(8)? <= end {
        let kind = u16_at(bytes, at)?;
        let header = u16_at(bytes, at + 2)? as usize;
        let size = u32_at(bytes, at + 4)? as usize;
        // Every chunk has an 8-byte header inside its declared size; a smaller one cannot
        // describe where its fields or attributes lie.
        if header < 8 || size < header {
            break;
        }
        let Some(next) = at.checked_add(size) else {
            break;
        };
        if next > end {
            break;
        }
        match kind {
            STRING_POOL if pool.is_none() => pool = Some(Pool::parse(bytes, at)?),
            START_ELEMENT => {
                let pool = pool.as_ref()?;
                stack.push(element(bytes, at, header, pool)?);
            }
            END_ELEMENT => {
                let node = stack.pop()?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node),
                }
            }
            _ => {}
        }
        at = next;
    }
    // A truncated document still has its elements; keep what was read.
    if root.is_none() && !stack.is_empty() {
        root = Some(stack.remove(0));
    }
    Some(Document { root: root? })
}

fn element(bytes: &[u8], at: usize, header: usize, pool: &Pool) -> Option<Node> {
    let name = pool.get(u32_at(bytes, at + 20)? as usize)?.to_owned();
    let start = u16_at(bytes, at + 24)? as usize;
    let step = u16_at(bytes, at + 26)? as usize;
    let count = u16_at(bytes, at + 28)? as usize;
    let mut attrs = Vec::with_capacity(count);
    for index in 0..count {
        let attr = at + header + start + index * step;
        let name = pool.get(u32_at(bytes, attr + 4)? as usize)?.to_owned();
        let data = u32_at(bytes, attr + 16)?;
        let kind = *bytes.get(attr + 15)?;
        let value = match kind {
            0x01 | 0x02 => Value::Ref(data),
            0x03 => Value::Str(pool.get(data as usize)?.to_owned()),
            0x04 => Value::Float(f32::from_bits(data)),
            0x10..=0x12 => Value::Int(data as i32),
            0x1c..=0x1f => Value::Int(color(kind, data)? as i32),
            _ => Value::Other,
        };
        attrs.push(Attr { name, value });
    }
    Some(Node {
        name,
        attrs,
        children: Vec::new(),
    })
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    Some(u16::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

pub(super) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

/// Expand an Android color value to ARGB8. `kind` is the resource value type byte: ARGB8
/// (0x1c), RGB8 (0x1d), ARGB4 (0x1e) or RGB4 (0x1f).
pub(super) fn color(kind: u8, data: u32) -> Option<u32> {
    fn nibble(value: u32) -> u32 {
        (value & 0xf) * 0x11
    }
    match kind {
        0x1c => Some(data),
        0x1d => Some(0xff00_0000 | (data & 0x00ff_ffff)),
        0x1e => Some(
            (nibble(data >> 12) << 24)
                | (nibble(data >> 8) << 16)
                | (nibble(data >> 4) << 8)
                | nibble(data),
        ),
        0x1f => {
            Some(0xff00_0000 | (nibble(data >> 8) << 16) | (nibble(data >> 4) << 8) | nibble(data))
        }
        _ => None,
    }
}

/// The string pool shared by AXML chunks and the resource table's global names.
pub(super) struct Pool {
    strings: Vec<String>,
    size: usize,
}

impl Pool {
    pub(super) fn parse(bytes: &[u8], at: usize) -> Option<Pool> {
        if u16_at(bytes, at)? != STRING_POOL {
            return None;
        }
        let header = u16_at(bytes, at + 2)? as usize;
        let size = u32_at(bytes, at + 4)? as usize;
        let count = u32_at(bytes, at + 8)? as usize;
        let flags = u32_at(bytes, at + 16)?;
        let start = u32_at(bytes, at + 20)? as usize;
        // The fixed header is 28 bytes and the strings start after the offset table; a string
        // may read only inside this chunk, never into the chunk that follows it.
        if header < 28 || size < header || (count > 0 && start < header) {
            return None;
        }
        let end = at.checked_add(size)?;
        let chunk = bytes.get(..end)?;
        let header_at = at.checked_add(header)?;
        // The count is untrusted: never reserve more slots than the offset table can hold.
        let capacity = count.min(chunk.len().saturating_sub(header_at) / 4);
        let mut strings = Vec::with_capacity(capacity);
        for index in 0..count {
            let offset_at = header_at.checked_add(index.checked_mul(4)?)?;
            let offset = u32_at(chunk, offset_at)? as usize;
            let text_at = at.checked_add(start)?.checked_add(offset)?;
            strings.push(text(chunk, text_at, flags & UTF8_FLAG != 0)?);
        }
        Some(Pool { strings, size })
    }

    pub(super) fn get(&self, index: usize) -> Option<&str> {
        self.strings.get(index).map(String::as_str)
    }

    pub(super) fn size(&self) -> usize {
        self.size
    }
}

fn text(bytes: &[u8], start: usize, utf8: bool) -> Option<String> {
    if utf8 {
        let (_, at) = length8(bytes, start)?;
        let (length, at) = length8(bytes, at)?;
        let slice = bytes.get(at..at + length)?;
        Some(std::str::from_utf8(slice).ok()?.to_owned())
    } else {
        let (length, at) = length16(bytes, start)?;
        let slice = bytes.get(at..at.checked_add(length.checked_mul(2)?)?)?;
        let units: Vec<u16> = slice
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        String::from_utf16(&units).ok()
    }
}

/// A UTF-8 string's two lengths. Both use the high bit as a second length byte.
fn length8(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let first = *bytes.get(at)?;
    if first & 0x80 == 0 {
        Some((first as usize, at + 1))
    } else {
        Some((
            ((first & 0x7f) as usize) << 8 | *bytes.get(at + 1)? as usize,
            at + 2,
        ))
    }
}

/// A UTF-16 string's length, with the high bit as a second length word.
fn length16(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let first = u16_at(bytes, at)?;
    if first & 0x8000 == 0 {
        Some((first as usize, at + 2))
    } else {
        Some((
            ((first & 0x7fff) as usize) << 16 | u16_at(bytes, at + 2)? as usize,
            at + 4,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_types_expand_to_argb8() {
        assert_eq!(color(0x1c, 0x80ff_0000), Some(0x80ff_0000));
        assert_eq!(color(0x1d, 0x00ff_0000), Some(0xffff_0000));
        assert_eq!(color(0x1e, 0x8f0a), Some(0x88ff_00aa));
        assert_eq!(color(0x1f, 0x0f0a), Some(0xffff_00aa));
        assert_eq!(color(0x03, 0), None);
    }

    #[test]
    fn a_pool_with_an_untrusted_count_does_not_preallocate() {
        let mut bytes = vec![0u8; 40];
        bytes[0..2].copy_from_slice(&STRING_POOL.to_le_bytes());
        bytes[2..4].copy_from_slice(&28u16.to_le_bytes());
        bytes[4..8].copy_from_slice(&40u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Pool::parse(&bytes, 0).is_none());
    }

    #[test]
    fn a_pool_string_offset_may_not_read_past_its_chunk() {
        let mut bytes = vec![0u8; 200];
        bytes[0..2].copy_from_slice(&STRING_POOL.to_le_bytes());
        bytes[2..4].copy_from_slice(&28u16.to_le_bytes());
        bytes[4..8].copy_from_slice(&40u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&32u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&100u32.to_le_bytes());
        assert!(
            Pool::parse(&bytes, 0).is_none(),
            "the string data lies past the pool's declared size"
        );
    }

    #[test]
    fn reads_at_the_end_of_the_address_space_report_no_value() {
        let bytes = [0u8; 8];
        assert_eq!(u16_at(&bytes, usize::MAX), None);
        assert_eq!(u16_at(&bytes, usize::MAX - 1), None);
        assert_eq!(u32_at(&bytes, usize::MAX), None);
        assert_eq!(u32_at(&bytes, usize::MAX - 2), None);
    }

    /// A document whose string pool holds the single string `x` and whose root element is a
    /// `x` element with no attributes and the given header size.
    fn document_with_element_header(header: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut pool = Vec::new();
        pool.extend_from_slice(&STRING_POOL.to_le_bytes());
        pool.extend_from_slice(&28u16.to_le_bytes());
        pool.extend_from_slice(&36u32.to_le_bytes());
        pool.extend_from_slice(&1u32.to_le_bytes());
        pool.extend_from_slice(&0u32.to_le_bytes());
        pool.extend_from_slice(&0u32.to_le_bytes());
        pool.extend_from_slice(&32u32.to_le_bytes());
        pool.extend_from_slice(&0u32.to_le_bytes());
        // The string offset table: one entry, offset 0 from the string data start.
        pool.extend_from_slice(&0u32.to_le_bytes());
        pool.extend_from_slice(&1u16.to_le_bytes());
        pool.extend_from_slice(&u16::from(b'x').to_le_bytes());
        let mut element = Vec::new();
        element.extend_from_slice(&START_ELEMENT.to_le_bytes());
        element.extend_from_slice(&header.to_le_bytes());
        element.extend_from_slice(&32u32.to_le_bytes());
        element.extend_from_slice(&[0u8; 24]);
        bytes.extend_from_slice(&XML.to_le_bytes());
        bytes.extend_from_slice(&8u16.to_le_bytes());
        let total = 8 + pool.len() + element.len();
        bytes.extend_from_slice(&(total as u32).to_le_bytes());
        bytes.extend_from_slice(&pool);
        bytes.extend_from_slice(&element);
        bytes
    }

    #[test]
    fn a_chunk_with_a_header_smaller_than_its_own_is_ignored() {
        let control = document_with_element_header(16);
        let parsed = parse(&control).expect("the control document with a 16-byte header parses");
        assert_eq!(parsed.root.name, "x");
        assert!(
            parse(&document_with_element_header(0)).is_none(),
            "a chunk header of zero does not describe an element"
        );
    }
}
