//! The sidebar's places, and the machine-owned file that remembers their order.
//!
//! ```kdl
//! favourites {
//!     place "home"
//!     place "folder:/home/me/Projects" name="Projects" path="/home/me/Projects"
//! }
//! locations {
//!     place "root"
//!     place "volume:1A2B-3C4D" name="Backup" path="/run/media/me/Backup"
//! }
//! ```
//!
//! A place is its `id`, never its position. `path` is written only where the app cannot derive
//! it, and `name` overrides the label. A place whose folder is gone keeps its row in the file,
//! and nodes this release does not know are copied back untouched.

mod builtin;

use crate::config;
use crate::drives::Drives;
use crate::icons;
use builtin::{BUILTINS, builtin};
use kdl::{KdlDocument, KdlEntry, KdlNode};
use rune::Icon;
use rune_kit::glyphs;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const FILE: &str = "places.kdl";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Favourites,
    Locations,
}

impl Section {
    pub const ALL: [Section; 2] = [Section::Favourites, Section::Locations];

    pub fn title(self) -> &'static str {
        match self {
            Section::Favourites => "Favourites",
            Section::Locations => "Locations",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Section::Favourites => "favourites",
            Section::Locations => "locations",
        }
    }

    fn list(self, places: &Places) -> &[Place] {
        match self {
            Section::Favourites => &places.favourites,
            Section::Locations => &places.locations,
        }
    }

    fn list_mut(self, places: &mut Places) -> &mut Vec<Place> {
        match self {
            Section::Favourites => &mut places.favourites,
            Section::Locations => &mut places.locations,
        }
    }

    fn index(self) -> usize {
        match self {
            Section::Favourites => 0,
            Section::Locations => 1,
        }
    }
}

#[derive(Clone)]
pub struct Place {
    pub id: String,
    pub name: String,
    pub icon: &'static Icon,
    pub path: PathBuf,
    pub hidden: bool,
}

impl Place {
    /// A volume place, remembered by its drive's id (`volume:…`) rather than a folder path.
    pub fn is_volume(&self) -> bool {
        self.id.starts_with("volume:")
    }

    /// Whether the row shows, knowing the drives: a listed volume's place mirrors its drive
    /// row (shown mounted or mountable, so the place menu can mount it), while an unlisted
    /// one (a probe that found nothing, the web build) falls back to its stored path.
    pub fn is_available_on(&self, drives: &Drives) -> bool {
        if self.hidden {
            return false;
        }
        if self.is_volume() && drives.find(&self.id).is_some() {
            return true;
        }
        crate::vfs::exists(&self.path)
    }

    /// The folder this place opens right now: a volume follows its drive to the drive's
    /// current mountpoint when the drive is listed and mounted, so a remount elsewhere wins
    /// over the stored path. Anything else opens where it is stored.
    pub fn live_path(&self, drives: &Drives) -> PathBuf {
        if self.is_volume()
            && let Some(mount) = drives.find(&self.id).and_then(|drive| drive.path())
        {
            return mount.to_path_buf();
        }
        self.path.clone()
    }
}

fn label_for(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn icon_for(id: &str) -> &'static Icon {
    if id.starts_with("file:") {
        &glyphs::FILE
    } else if id.starts_with("volume:") {
        &icons::DRIVE
    } else {
        &glyphs::FOLDER
    }
}

#[derive(Default)]
pub struct Places {
    state: config::State,
    favourites: Vec<Place>,
    locations: Vec<Place>,
    extra: Vec<KdlNode>,
    section_extra: [Vec<KdlNode>; 2],
}

impl Places {
    pub fn load() -> Places {
        Places::open(config::State::load(FILE))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Places {
        Places::open(config::State::at(path))
    }

    fn open(state: config::State) -> Places {
        let mut places = Places {
            state,
            ..Places::default()
        };
        let parsed = match places.state.read() {
            Some(text) => match parse(&text) {
                Ok(parsed) => {
                    // Entries of the wrong type are skipped, not silently reinterpreted
                    // (`hidden=123` showing the place): say so where a syntax error is said.
                    if parsed.skipped > 0 {
                        places.state.fail(&format!(
                            "{} skipped place entries had a value of the wrong type (an id, \
                             path or name that is not text, or a hidden that is not true or \
                             false). The rest of the sidebar’s places still show.",
                            parsed.skipped
                        ));
                    }
                    parsed
                }
                Err(err) => {
                    places
                        .state
                        .fail(&format!("{err}. The sidebar shows its default places."));
                    Parsed::default()
                }
            },
            None => Parsed::default(),
        };
        places.adopt(parsed);
        places
    }

    pub fn error(&self) -> Option<&str> {
        self.state.error()
    }

    pub fn places(&self, section: Section) -> &[Place] {
        section.list(self)
    }

    pub fn get(&self, id: &str) -> Option<&Place> {
        Section::ALL
            .iter()
            .flat_map(|section| section.list(self))
            .find(|place| place.id == id)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let mut changed = false;
        for section in Section::ALL {
            for place in section.list_mut(self) {
                if place.id == id && !place.hidden {
                    place.hidden = true;
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        let mut changed = false;
        for section in Section::ALL {
            for place in section.list_mut(self) {
                if place.id == id && place.name != name {
                    place.name = name.to_owned();
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn move_path(&mut self, old: &Path, new: &Path) -> bool {
        if old == new {
            return false;
        }
        let derived = label_for(old);
        let mut moved = false;
        let mut moved_ids = BTreeSet::new();
        let mut moved_positions = Vec::new();
        for section in Section::ALL {
            let list = section.list_mut(self);
            for (index, place) in list.iter_mut().enumerate() {
                // A place for a folder inside the moved one follows its ancestor too: the
                // folder's new path carries every remembered folder under it.
                let Ok(rest) = place.path.strip_prefix(old) else {
                    continue;
                };
                if place.path == old && place.name == derived {
                    place.name = label_for(new);
                }
                // `join` with an empty rest appends a trailing slash; the moved folder itself
                // is exactly `new`, so its id and path stay in the same spelling as a fresh one.
                place.path = if rest.as_os_str().is_empty() {
                    new.to_path_buf()
                } else {
                    new.join(rest)
                };
                if let Some((kind @ ("folder" | "file"), _)) = place.id.split_once(':') {
                    place.id = format!("{kind}:{}", place.path.display());
                }
                moved_ids.insert(place.id.clone());
                moved_positions.push((section, index));
                moved = true;
            }
        }
        if !moved {
            return false;
        }
        // A stale place already holding a moved destination id would shadow the moved row, so
        // only the moved copy of each id survives.
        for section in Section::ALL {
            let list = section.list_mut(self);
            let mut at = 0;
            list.retain(|place| {
                let keep =
                    !moved_ids.contains(&place.id) || moved_positions.contains(&(section, at));
                at += 1;
                keep
            });
        }
        moved
    }

    pub fn insert(
        &mut self,
        section: Section,
        index: usize,
        paths: &[PathBuf],
        drives: &Drives,
    ) -> bool {
        let mut fresh = Vec::new();
        for path in paths {
            if !crate::vfs::exists(path) || fresh.iter().any(|place: &Place| place.path == *path) {
                continue;
            }
            match self.find_path(path).cloned() {
                Some(place) if !place.hidden => continue,
                Some(mut place) => {
                    self.take(&place.id);
                    place.hidden = false;
                    fresh.push(place);
                }
                None => {
                    let id = place_id(path);
                    fresh.push(Place {
                        name: label_for(path),
                        icon: icon_for(&id),
                        id,
                        path: path.clone(),
                        hidden: false,
                    });
                }
            }
        }
        if fresh.is_empty() {
            return false;
        }
        let at = {
            // The index counts the places on screen, which is the volume-aware set `reorder`
            // and the sidebar both read (`is_available_on`): a listed but unmounted volume
            // holds a visible slot its stored path alone would not.
            let list = section.list(self);
            list.iter()
                .enumerate()
                .filter(|(_, place)| place.is_available_on(drives))
                .map(|(at, _)| at)
                .nth(index)
                .unwrap_or(list.len())
        };
        let list = section.list_mut(self);
        for (offset, place) in fresh.into_iter().enumerate() {
            list.insert(at + offset, place);
        }
        true
    }

    fn find_path(&self, path: &Path) -> Option<&Place> {
        Section::ALL
            .iter()
            .flat_map(|section| section.list(self))
            .find(|place| place.path == path)
    }

    fn take(&mut self, id: &str) -> Option<Place> {
        let mut taken = None;
        for section in Section::ALL {
            let list = section.list_mut(self);
            let mut at = 0;
            while at < list.len() {
                if list[at].id == id {
                    let place = list.remove(at);
                    if taken.is_none() {
                        taken = Some(place);
                    }
                } else {
                    at += 1;
                }
            }
        }
        taken
    }

    pub fn reorder(&mut self, section: Section, from: usize, to: usize, drives: &Drives) -> bool {
        if from == to {
            return false;
        }
        let places = section.list_mut(self);
        let slots: Vec<usize> = places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_available_on(drives))
            .map(|(index, _)| index)
            .collect();
        if from >= slots.len() || to >= slots.len() {
            return false;
        }
        let mut shown: Vec<Place> = slots.iter().map(|&slot| places[slot].clone()).collect();
        let moved = shown.remove(from);
        shown.insert(to, moved);
        for (&slot, place) in slots.iter().zip(shown) {
            places[slot] = place;
        }
        true
    }

    pub fn save(&mut self) {
        self.state.write(&render(self));
    }

    fn adopt(&mut self, parsed: Parsed) {
        let Parsed {
            entries,
            extra,
            section_extra,
            skipped: _,
        } = parsed;
        // Resolved once for the whole load: every home-anchored builtin, adopted or
        // stored without a path, asks for the same home, and resolving it stats it.
        let home = crate::app::home_dir();
        self.extra = extra;
        self.section_extra = section_extra;
        let mut seen = BTreeSet::new();
        for (section, entry) in entries {
            if let Some(place) = entry.resolve(home.as_deref()) {
                // A later block wins over an earlier one with the same id, as views
                // keep-last does: the hand edit closest to the end is the intent.
                seen.insert(place.id.clone());
                for other in Section::ALL {
                    other
                        .list_mut(self)
                        .retain(|existing| existing.id != place.id);
                }
                section.list_mut(self).push(place);
            }
        }
        for builtin in BUILTINS.iter() {
            if !seen.contains(builtin.id)
                && let Some(place) = builtin.place_with(home.as_deref())
            {
                builtin.section.list_mut(self).push(place);
            }
        }
    }
}

struct Stored {
    id: String,
    path: Option<PathBuf>,
    name: Option<String>,
    hidden: bool,
}

impl Stored {
    fn resolve(self, home: Option<&Path>) -> Option<Place> {
        if let Some(builtin) = builtin(&self.id) {
            let path = self.path.or_else(|| builtin.path_with(home))?;
            return Some(Place {
                id: self.id,
                name: self.name.unwrap_or_else(|| builtin.name.to_owned()),
                icon: builtin.icon,
                path,
                hidden: self.hidden,
            });
        }
        let path = self.path?;
        Some(Place {
            name: self.name.unwrap_or_else(|| label_for(&path)),
            icon: icon_for(&self.id),
            id: self.id,
            path,
            hidden: self.hidden,
        })
    }
}

#[derive(Default)]
struct Parsed {
    entries: Vec<(Section, Stored)>,
    extra: Vec<KdlNode>,
    section_extra: [Vec<KdlNode>; 2],
    /// `place` entries dropped for a value of the wrong type, counted for `open` to report.
    skipped: usize,
}

fn parse(text: &str) -> Result<Parsed, String> {
    let doc: KdlDocument = text.parse().map_err(|err: kdl::KdlError| err.to_string())?;
    let mut parsed = Parsed::default();
    for node in doc.nodes() {
        match node.name().value() {
            // A second block of the same kind merges into the first rather than replacing
            // it: hand-edits and merges duplicate blocks, and only the last block's places
            // showing is corruption wearing a plan.
            "favourites" => {
                let section = Section::Favourites;
                let (stored_places, extra, skipped) = stored(node);
                parsed
                    .entries
                    .extend(stored_places.into_iter().map(|entry| (section, entry)));
                parsed.section_extra[section.index()].extend(extra);
                parsed.skipped += skipped;
            }
            "locations" => {
                let section = Section::Locations;
                let (stored_places, extra, skipped) = stored(node);
                parsed
                    .entries
                    .extend(stored_places.into_iter().map(|entry| (section, entry)));
                parsed.section_extra[section.index()].extend(extra);
                parsed.skipped += skipped;
            }
            _ => parsed.extra.push(node.clone()),
        }
    }
    Ok(parsed)
}

/// The places a `favourites`/`locations` block names, its unknown child nodes, and how many
/// `place` entries were dropped instead: an entry whose id, path or name is not text, or
/// whose `hidden` is not a boolean, is skipped whole rather than read as absent/`false`
/// (which would show a place the file hid, under a name the file never gave).
fn stored(node: &KdlNode) -> (Vec<Stored>, Vec<KdlNode>, usize) {
    let mut places = Vec::new();
    let mut extra = Vec::new();
    let mut skipped = 0;
    for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
        if child.name().value() != "place" {
            extra.push(child.clone());
            continue;
        }
        let Some(id) = child.get(0).and_then(|entry| entry.as_string()) else {
            skipped += 1;
            continue;
        };
        let mut path = None;
        let mut name = None;
        let mut hidden = false;
        let mut wrong_type = false;
        for entry in child.entries() {
            let Some(key) = entry.name().map(|name| name.value()) else {
                continue;
            };
            match key {
                "path" => match entry.value().as_string() {
                    Some(value) => path = Some(PathBuf::from(value)),
                    None => wrong_type = true,
                },
                "name" => match entry.value().as_string() {
                    Some(value) => name = Some(value.to_owned()),
                    None => wrong_type = true,
                },
                "hidden" => match entry.value().as_bool() {
                    Some(value) => hidden = value,
                    None => wrong_type = true,
                },
                _ => {}
            }
        }
        if wrong_type {
            skipped += 1;
            continue;
        }
        places.push(Stored {
            id: id.to_owned(),
            path,
            name,
            hidden,
        });
    }
    (places, extra, skipped)
}

const HEADER: &str = "// The sidebar's places, in the order they are shown. Sheath owns this file:\n\
                      // a place is its id, and `path` and `name` override what the app derives.\n";

fn render(places: &Places) -> String {
    // Unknown nodes, at the root or inside a section, keep their original formatting through
    // the KDL formatter; files the app owns (the common case) are written directly without
    // building or formatting a document.
    if !places.extra.is_empty() || places.section_extra.iter().any(|extra| !extra.is_empty()) {
        return render_document(places);
    }
    let mut out = String::with_capacity(
        HEADER.len()
            + places.favourites.len().saturating_mul(64)
            + places.locations.len().saturating_mul(64)
            + 64,
    );
    out.push_str(HEADER);
    for section in Section::ALL {
        out.push_str(section.key());
        out.push_str(" {\n");
        for place in section.list(places) {
            out.push_str("    place ");
            write_kdl_string(&mut out, &place.id);
            let builtin = builtin(&place.id);
            let derived_path = builtin.and_then(|builtin| builtin.path());
            if derived_path.as_deref() != Some(place.path.as_path()) {
                out.push_str(" path=");
                write_kdl_string(&mut out, &place.path.to_string_lossy());
            }
            if builtin.is_none_or(|builtin| builtin.name != place.name.as_str()) {
                out.push_str(" name=");
                write_kdl_string(&mut out, &place.name);
            }
            if place.hidden {
                out.push_str(" hidden=#true");
            }
            out.push('\n');
        }
        out.push_str("}\n");
    }
    out
}

/// The original KDL-document formatter, kept for `extra` nodes (whose formatting must stay
/// untouched) and as the parity reference in tests.
fn render_document(places: &Places) -> String {
    let mut doc = KdlDocument::new();
    for node in &places.extra {
        doc.nodes_mut().push(node.clone());
    }
    for section in Section::ALL {
        let mut node = KdlNode::new(section.key());
        let mut children = KdlDocument::new();
        for place in section.list(places) {
            children.nodes_mut().push(place_node(place));
        }
        for extra in &places.section_extra[section.index()] {
            children.nodes_mut().push(extra.clone());
        }
        node.set_children(children);
        doc.nodes_mut().push(node);
    }
    doc.autoformat();
    format!("{HEADER}{doc}")
}

/// Writes a KDL string value exactly as `KdlValue`'s display does: a plain identifier stays
/// bare, and anything else is quoted with KDL's single-line escapes.
fn write_kdl_string(out: &mut String, value: &str) {
    if !value.is_empty() && is_plain_ident(value) {
        out.push_str(value);
        return;
    }
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' | '"' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            other
                if is_disallowed_unicode(other)
                    || matches!(other, '\u{000B}' | '\u{0085}' | '\u{2028}' | '\u{2029}') =>
            {
                out.push_str(&format!("\\u{{{:04X}}}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// Mirrors kdl's identifier test so plain values match the formatter's bare output.
fn is_plain_ident(ident: &str) -> bool {
    if ident.is_empty()
        || ident.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        || req_prefix_digit(ident)
        || matches!(ident, "inf" | "-inf" | "nan" | "true" | "false" | "null")
    {
        return false;
    }
    !ident.chars().any(is_disallowed_ident_char)
}

fn req_prefix_digit(ident: &str) -> bool {
    let mut chars = ident.chars();
    if !matches!(chars.next(), Some('.' | '-' | '+')) {
        return false;
    }
    let mut next = chars.next();
    if next == Some('.') {
        next = chars.next();
    }
    next.is_some_and(|ch| ch.is_ascii_digit())
}

fn is_disallowed_ident_char(ch: char) -> bool {
    matches!(
        ch,
        '\\' | '/' | '(' | ')' | '{' | '}' | '[' | ']' | ';' | '"' | '#' | '='
    ) || matches!(
        ch,
        '\u{000D}' | '\u{000A}' | '\u{0085}' | '\u{000B}' | '\u{000C}' | '\u{2028}' | '\u{2029}'
    ) || is_unicode_space(ch)
        || is_disallowed_unicode(ch)
}

fn is_unicode_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}' | '\u{0020}' | '\u{00A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

fn is_disallowed_unicode(ch: char) -> bool {
    matches!(
        ch,
        '\u{0000}'..='\u{0008}'
            | '\u{000E}'..='\u{001F}'
            | '\u{200E}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn place_id(path: &Path) -> String {
    format!(
        "{}:{}",
        if crate::vfs::is_dir(path) {
            "folder"
        } else {
            "file"
        },
        path.display()
    )
}

fn place_node(place: &Place) -> KdlNode {
    let mut node = KdlNode::new("place");
    node.push(KdlEntry::new(place.id.clone()));
    let builtin = builtin(&place.id);
    let derived_path = builtin.and_then(|builtin| builtin.path());
    if derived_path.as_deref() != Some(place.path.as_path()) {
        node.push(KdlEntry::new_prop(
            "path",
            place.path.to_string_lossy().into_owned(),
        ));
    }
    if builtin.is_none_or(|builtin| builtin.name != place.name.as_str()) {
        node.push(KdlEntry::new_prop("name", place.name.clone()));
    }
    if place.hidden {
        node.push(KdlEntry::new_prop("hidden", true));
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: &str, name: &str, path: &str, hidden: bool) -> Place {
        Place {
            id: id.to_owned(),
            name: name.to_owned(),
            icon: icon_for(id),
            path: PathBuf::from(path),
            hidden,
        }
    }

    #[test]
    fn direct_render_matches_the_kdl_formatter_and_round_trips() {
        let places = Places {
            favourites: vec![
                place(
                    "folder:/tmp/quote\\\"slash",
                    "line\nbreak\t\"quoted\" \\ slash café [x] = y #; 1",
                    "/tmp/a b/\"q\"/back\\slash\nline\t–café",
                    false,
                ),
                place("folder:/tmp/plain", "true", "/tmp/plain", true),
                place("folder:/tmp/numeric", "123", "/tmp/numeric", false),
                place("folder:/tmp/signed", "-1", "/tmp/signed", false),
                place("folder:/tmp/home", "home", "/tmp/home", false),
            ],
            locations: vec![place(
                "volume:1A2B-3C4D",
                "Backup \u{00A0} drive",
                "/run/media/backup",
                false,
            )],
            ..Places::default()
        };
        let rendered = render(&places);
        assert_eq!(
            rendered,
            render_document(&places),
            "the direct writer matches the KDL formatter byte for byte"
        );
        let parsed = parse(&rendered).expect("rendered places parse back");
        assert_eq!(parsed.skipped, 0);
        let mut favourites = Vec::new();
        let mut locations = Vec::new();
        for (section, entry) in &parsed.entries {
            match section {
                Section::Favourites => favourites.push(entry),
                Section::Locations => locations.push(entry),
            }
        }
        assert_eq!(favourites.len(), places.favourites.len());
        assert_eq!(locations.len(), places.locations.len());
        for (stored, original) in favourites.iter().zip(places.favourites.iter()) {
            assert_eq!(stored.id, original.id);
            assert_eq!(stored.path.as_deref(), Some(original.path.as_path()));
            assert_eq!(stored.name.as_deref(), Some(original.name.as_str()));
            assert_eq!(stored.hidden, original.hidden);
        }
        for (stored, original) in locations.iter().zip(places.locations.iter()) {
            assert_eq!(stored.id, original.id);
            assert_eq!(stored.path.as_deref(), Some(original.path.as_path()));
            assert_eq!(stored.name.as_deref(), Some(original.name.as_str()));
            assert_eq!(stored.hidden, original.hidden);
        }
    }

    #[test]
    fn builtin_place_omits_derived_fields_like_before() {
        let Some(root) = builtin("root") else {
            return;
        };
        let Some(path) = root.path() else {
            return;
        };
        let mut places = Places::default();
        places.favourites.push(Place {
            id: "root".to_owned(),
            name: root.name.to_owned(),
            icon: root.icon,
            path,
            hidden: false,
        });
        let rendered = render(&places);
        assert_eq!(rendered, render_document(&places));
        let parsed = parse(&rendered).expect("builtin place parses back");
        let stored = parsed
            .entries
            .iter()
            .find(|(_, entry)| entry.id == "root")
            .map(|(_, entry)| entry)
            .expect("the root place parses back");
        assert!(stored.path.is_none());
        assert!(stored.name.is_none());
    }

    #[test]
    fn direct_render_escapes_line_separators_and_unusual_identifiers() {
        let mut places = Places::default();
        places.favourites.push(place(
            "folder:/tmp/controls",
            "vt\u{000B}nel\u{0085}ls\u{2028}ps\u{2029}ctl\u{0001}zw\u{200B}",
            "/tmp/controls",
            false,
        ));
        places
            .favourites
            .push(place("folder:/tmp/dot", "-.5", "/tmp/dot", false));
        let rendered = render(&places);
        let parsed = parse(&rendered).expect("the rendered places parse back");
        assert_eq!(parsed.skipped, 0);
        assert_eq!(parsed.entries.len(), places.favourites.len());
        let names: Vec<String> = parsed
            .entries
            .iter()
            .filter_map(|(_, entry)| entry.name.clone())
            .collect();
        assert!(names.iter().any(|name| name == "-.5"));
        assert!(
            names
                .iter()
                .any(|name| name.contains('\u{000B}') && name.contains('\u{2029}'))
        );
    }

    #[test]
    fn extra_nodes_keep_the_original_formatter() {
        let mut places = Places {
            favourites: vec![place("folder:/tmp/alpha", "alpha", "/tmp/alpha", false)],
            ..Places::default()
        };
        let extra: KdlDocument = "custom \"node\" {\n    nested 1\n}\n".parse().unwrap();
        places.extra = extra.nodes().to_vec();
        assert_eq!(render(&places), render_document(&places));
        let rendered = render(&places);
        assert!(rendered.contains("custom"));
        assert!(rendered.contains("nested 1"));
    }

    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_places_render() {
        for count in [1_000usize, 5_000, 10_000] {
            let mut places = Places::default();
            for index in 0..count {
                let place = place(
                    &format!("folder:/home/you/projects/project-{index}/subfolder"),
                    &format!("Project {index}"),
                    &format!("/home/you/projects/project-{index}/subfolder"),
                    index % 7 == 0,
                );
                if index % 2 == 0 {
                    places.favourites.push(place);
                } else {
                    places.locations.push(place);
                }
            }
            let median = |mut samples: Vec<f64>| {
                samples.sort_by(f64::total_cmp);
                samples[samples.len() / 2]
            };
            let mut old = Vec::new();
            let mut new = Vec::new();
            for _ in 0..5 {
                let at = std::time::Instant::now();
                std::hint::black_box(render_document(&places));
                old.push(at.elapsed().as_secs_f64() * 1e3);
                let at = std::time::Instant::now();
                std::hint::black_box(render(&places));
                new.push(at.elapsed().as_secs_f64() * 1e3);
            }
            let old = median(old);
            let new = median(new);
            println!(
                "perf_places_render {count} places: old {old:.4} ms, direct {new:.4} ms ({:.1}x)",
                old / new
            );
        }
    }

    #[test]
    fn moving_a_folder_follows_places_inside_it_and_drops_stale_destination_copies() {
        let mut places = Places::default();
        places
            .favourites
            .push(place("folder:/tmp/old", "old", "/tmp/old", false));
        places.favourites.push(place(
            "folder:/tmp/old/child",
            "child",
            "/tmp/old/child",
            false,
        ));
        places
            .locations
            .push(place("folder:/tmp/new", "new", "/tmp/new", true));

        assert!(places.move_path(Path::new("/tmp/old"), Path::new("/tmp/new")));

        let moved = places
            .get("folder:/tmp/new")
            .expect("the moved place takes the destination id");
        assert_eq!(moved.path, PathBuf::from("/tmp/new"));
        assert_eq!(moved.name, "new", "a derived name follows the rename");
        assert!(
            !moved.hidden,
            "the moved place replaces the stale hidden copy"
        );
        let child = places
            .get("folder:/tmp/new/child")
            .expect("a place inside the folder follows the folder");
        assert_eq!(child.path, PathBuf::from("/tmp/new/child"));
        assert_eq!(child.name, "child");
        assert_eq!(
            Section::ALL
                .iter()
                .flat_map(|section| places.places(*section))
                .filter(|place| place.id == "folder:/tmp/new")
                .count(),
            1,
            "one place holds the destination id"
        );
        assert!(
            !places.move_path(Path::new("/tmp/old"), Path::new("/tmp/old")),
            "a move to the same path changes nothing"
        );
    }

    #[test]
    fn duplicate_blocks_merge_and_wrong_typed_entries_are_reported_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            "favourites {\n    place \"folder:/tmp/alpha\" path=\"/tmp/alpha\"\n}\n\
             favourites {\n    place \"folder:/tmp/beta\" path=\"/tmp/beta\"\n}\n\
             locations {\n    place \"folder:/tmp/gamma\" path=\"/tmp/gamma\"\n    \
             place \"folder:/tmp/bad-path\" path=123\n    \
             place \"folder:/tmp/bad-hidden\" path=\"/tmp/bad-hidden\" hidden=123\n}\n",
        )
        .unwrap();

        let places = Places::at(path);
        assert!(
            places.get("folder:/tmp/alpha").is_some(),
            "the first favourites block still shows"
        );
        assert!(
            places.get("folder:/tmp/beta").is_some(),
            "the second favourites block merged instead of replacing the first"
        );
        assert!(places.get("folder:/tmp/gamma").is_some());
        assert!(
            places.get("folder:/tmp/bad-path").is_none(),
            "a numeric path is skipped, not read as no path"
        );
        assert!(
            places.get("folder:/tmp/bad-hidden").is_none(),
            "a numeric hidden is skipped, not read as visible"
        );
        let error = places.error().expect("the skipped entries are reported");
        assert!(
            error.contains("2 skipped place entries"),
            "the report counts and names the skipped entries: {error}"
        );
    }

    #[test]
    fn unknown_child_nodes_inside_sections_survive_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            "favourites {\n    place \"folder:/tmp/alpha\" path=\"/tmp/alpha\"\n    future \"keep\"\n}\n\
             locations {\n    future-location 42\n}\n",
        )
        .unwrap();
        let mut places = Places::at(path.clone());
        places.save();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("future keep"), "{text}");
        assert!(text.contains("future-location 42"), "{text}");
    }

    #[test]
    fn a_duplicate_id_across_sections_is_deduped_and_operations_reach_every_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            "favourites {\n    place \"folder:/tmp/dup\" name=\"One\" path=\"/tmp/dup\"\n}\n\
             locations {\n    place \"folder:/tmp/dup\" name=\"Two\" path=\"/tmp/dup\"\n}\n",
        )
        .unwrap();
        let mut places = Places::at(path);
        let copies = Section::ALL
            .iter()
            .flat_map(|section| places.places(*section))
            .filter(|place| place.id == "folder:/tmp/dup")
            .count();
        assert_eq!(copies, 1, "a duplicate id across sections is deduped");
        assert_eq!(
            places
                .get("folder:/tmp/dup")
                .map(|place| place.name.as_str()),
            Some("Two"),
            "the later section wins"
        );

        // Duplicates constructed directly still have every copy renamed, hidden and taken.
        let place = places.get("folder:/tmp/dup").unwrap().clone();
        places.favourites.push(place.clone());
        places.locations.push(place);
        assert!(places.rename("folder:/tmp/dup", "Renamed"));
        assert!(
            Section::ALL
                .iter()
                .flat_map(|section| places.places(*section))
                .filter(|place| place.id == "folder:/tmp/dup")
                .all(|place| place.name == "Renamed")
        );
        assert!(places.remove("folder:/tmp/dup"));
        assert!(
            Section::ALL
                .iter()
                .flat_map(|section| places.places(*section))
                .filter(|place| place.id == "folder:/tmp/dup")
                .all(|place| place.hidden)
        );
        assert!(places.take("folder:/tmp/dup").is_some());
        assert!(
            Section::ALL
                .iter()
                .flat_map(|section| places.places(*section))
                .all(|place| place.id != "folder:/tmp/dup")
        );
    }
}
