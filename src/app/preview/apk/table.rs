//! The resource table (`resources.arsc`). The manifest names the launcher icon by resource id,
//! and this maps that id to the file path that carries it, whatever the file is called.

use super::axml::{Pool, color, u16_at, u32_at};
use std::collections::HashMap;

const TABLE: u16 = 0x0002;
const PACKAGE: u16 = 0x0200;
const TYPE: u16 = 0x0201;

/// What an id resolves to: a file in the package, or a color the drawing paints with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Path(String),
    Color(u32),
}

enum Raw {
    Str(String),
    Ref(u32),
    Color(u32),
    Other,
}

#[derive(Default)]
pub(super) struct Table {
    entries: HashMap<(u8, u8, u16), Vec<(u16, Raw)>>,
}

impl Table {
    #[cfg(test)]
    pub(super) fn empty() -> Table {
        Table::default()
    }

    /// The value an id names, preferring the densest configuration that resolves.
    pub(super) fn resolve(&self, id: u32) -> Option<Value> {
        self.lookup(id, 0)
    }

    fn lookup(&self, id: u32, depth: u8) -> Option<Value> {
        if depth > 8 {
            return None;
        }
        let key = ((id >> 24) as u8, (id >> 16) as u8, id as u16);
        let mut candidates: Vec<&(u16, Raw)> = self.entries.get(&key)?.iter().collect();
        candidates.sort_by_key(|(density, _)| std::cmp::Reverse(*density));
        for (_, raw) in candidates {
            match raw {
                Raw::Str(path) => return Some(Value::Path(path.clone())),
                Raw::Color(color) => return Some(Value::Color(*color)),
                Raw::Ref(next) if *next != id => {
                    if let Some(value) = self.lookup(*next, depth + 1) {
                        return Some(value);
                    }
                }
                Raw::Ref(_) | Raw::Other => {}
            }
        }
        None
    }
}

pub(super) fn parse(bytes: &[u8]) -> Option<Table> {
    if u16_at(bytes, 0)? != TABLE {
        return None;
    }
    let packages = u32_at(bytes, 8)?;
    let global = Pool::parse(bytes, 12)?;
    let mut table = Table::default();
    let mut at = 12 + global.size();
    let mut seen = 0;
    while seen < packages && at.checked_add(8).is_some_and(|next| next <= bytes.len()) {
        let kind = u16_at(bytes, at)?;
        let size = u32_at(bytes, at + 4)? as usize;
        let Some(end) = at.checked_add(size) else {
            break;
        };
        if size < 8 || end > bytes.len() {
            break;
        }
        if kind == PACKAGE {
            package(bytes, at, size, &global, &mut table);
            seen += 1;
        }
        at = end;
    }
    Some(table)
}

fn package(bytes: &[u8], at: usize, size: usize, global: &Pool, table: &mut Table) {
    let Some(header) = u16_at(bytes, at + 2).map(usize::from) else {
        return;
    };
    let Some(id) = bytes.get(at + 8).copied() else {
        return;
    };
    let Some(end) = at.checked_add(size) else {
        return;
    };
    if header < 8 {
        return;
    }
    let Some(mut child) = at.checked_add(header) else {
        return;
    };
    while child.checked_add(8).is_some_and(|next| next <= end) {
        let Some(kind) = u16_at(bytes, child) else {
            return;
        };
        let Some(chunk_size) = u32_at(bytes, child + 4).map(|size| size as usize) else {
            return;
        };
        let Some(next) = child.checked_add(chunk_size) else {
            return;
        };
        if chunk_size < 8 || next > end {
            return;
        }
        if kind == TYPE {
            type_chunk(bytes, child, id, global, table);
        }
        child = next;
    }
}

fn type_chunk(bytes: &[u8], at: usize, package: u8, global: &Pool, table: &mut Table) {
    let Some(header) = u16_at(bytes, at + 2).map(usize::from) else {
        return;
    };
    let Some(id) = bytes.get(at + 8).copied() else {
        return;
    };
    let Some(count) = u32_at(bytes, at + 12) else {
        return;
    };
    let Some(start) = u32_at(bytes, at + 16).map(|start| start as usize) else {
        return;
    };
    // The configuration starts after the chunk's fixed fields; density is a `u16` 14 bytes in.
    let (Some(config_size), Some(density)) = (u32_at(bytes, at + 20), u16_at(bytes, at + 34))
    else {
        return;
    };
    let density = if config_size >= 16 { density } else { 0 };
    let Some(offsets_at) = at.checked_add(header) else {
        return;
    };
    let Some(entries_at) = at.checked_add(start) else {
        return;
    };
    for entry in 0..count as usize {
        // A resource id names its entry in 16 bits: a wider index is not an id, and wrapping
        // it would store this value under another entry's id.
        let Ok(index) = u16::try_from(entry) else {
            return;
        };
        let Some(offset) = entry
            .checked_mul(4)
            .and_then(|step| offsets_at.checked_add(step))
            .and_then(|offset_at| u32_at(bytes, offset_at))
        else {
            return;
        };
        if offset == u32::MAX {
            continue;
        }
        let Some((value, flags)) = entries_at
            .checked_add(offset as usize)
            .and_then(|entry_at| value_at(bytes, entry_at))
        else {
            continue;
        };
        // A bag is a style or a widget; a compact entry packs its value into its key field.
        if flags & 0x0001 != 0 || flags & 0x0008 != 0 {
            continue;
        }
        let kind = *bytes.get(value + 3).unwrap_or(&0);
        let raw = match kind {
            0x01 => match u32_at(bytes, value + 4) {
                Some(next) => Raw::Ref(next),
                None => Raw::Other,
            },
            0x03 => match u32_at(bytes, value + 4).and_then(|index| global.get(index as usize)) {
                Some(path) => Raw::Str(path.to_owned()),
                None => Raw::Other,
            },
            0x1c..=0x1f => u32_at(bytes, value + 4)
                .and_then(|data| color(kind, data))
                .map_or(Raw::Other, Raw::Color),
            _ => Raw::Other,
        };
        table
            .entries
            .entry((package, id, index))
            .or_default()
            .push((density, raw));
    }
}

/// The offset of a type's entry value: the entry header carries its own size.
fn value_at(bytes: &[u8], entry: usize) -> Option<(usize, u16)> {
    let size = u16_at(bytes, entry)? as usize;
    let flags = u16_at(bytes, entry + 2)?;
    Some((entry.checked_add(size)?, flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRING_POOL: u16 = 0x0001;

    fn pool(string: &str) -> Pool {
        let units: Vec<u16> = string.encode_utf16().collect();
        let start = 28 + 4;
        let len = start + 2 + units.len() * 2;
        let mut bytes = vec![0u8; len];
        bytes[0..2].copy_from_slice(&STRING_POOL.to_le_bytes());
        bytes[2..4].copy_from_slice(&28u16.to_le_bytes());
        bytes[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&(start as u32).to_le_bytes());
        bytes[start..start + 2].copy_from_slice(&(units.len() as u16).to_le_bytes());
        for (i, unit) in units.iter().enumerate() {
            bytes[start + 2 + i * 2..start + 4 + i * 2].copy_from_slice(&unit.to_le_bytes());
        }
        Pool::parse(&bytes, 0).expect("a one-string pool")
    }

    /// A type chunk with `count` entries whose offsets all name no entry except `entry`,
    /// which names a string value.
    fn type_chunk_bytes(count: usize, entry: usize) -> Vec<u8> {
        let header = 36usize;
        let start = header + count * 4;
        let len = start + 16;
        let mut bytes = vec![0u8; len];
        bytes[0..2].copy_from_slice(&TYPE.to_le_bytes());
        bytes[2..4].copy_from_slice(&(header as u16).to_le_bytes());
        bytes[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        bytes[8] = 1;
        bytes[12..16].copy_from_slice(&(count as u32).to_le_bytes());
        bytes[16..20].copy_from_slice(&(start as u32).to_le_bytes());
        bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
        bytes[34..36].copy_from_slice(&160u16.to_le_bytes());
        let offsets = &mut bytes[header..start];
        for slot in offsets.as_chunks_mut::<4>().0 {
            *slot = u32::MAX.to_le_bytes();
        }
        offsets[entry * 4..entry * 4 + 4].copy_from_slice(&0u32.to_le_bytes());
        bytes[start..start + 2].copy_from_slice(&8u16.to_le_bytes());
        bytes[start + 8..start + 10].copy_from_slice(&8u16.to_le_bytes());
        bytes[start + 11] = 0x03;
        bytes
    }

    #[test]
    fn a_type_entry_resolves_its_string_value() {
        let global = pool("res/icon.png");
        let mut table = Table::default();
        type_chunk(&type_chunk_bytes(1, 0), 0, 0x7f, &global, &mut table);
        assert_eq!(
            table.resolve(0x7f01_0000),
            Some(Value::Path("res/icon.png".into()))
        );
    }

    #[test]
    fn an_entry_index_past_u16_is_not_wrapped_onto_another_id() {
        let global = pool("res/icon.png");
        let mut table = Table::default();
        type_chunk(
            &type_chunk_bytes(65537, 65536),
            0,
            0x7f,
            &global,
            &mut table,
        );
        assert_eq!(
            table.resolve(0x7f01_0000),
            None,
            "entry 65536 must not land on entry 0"
        );
    }
}
