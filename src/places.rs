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
    // The volume-aware [`is_available_on`](Place::is_available_on) is what the sidebar,
    // `reorder` and `insert` read; this plainer form remains for callers with no drive list.
    #[allow(dead_code)]
    pub fn is_available(&self) -> bool {
        !self.hidden && crate::vfs::exists(&self.path)
    }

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

    pub fn folder(&self) -> PathBuf {
        if crate::vfs::is_dir(&self.path) {
            return self.path.clone();
        }
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.path.clone())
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
        for section in Section::ALL {
            if let Some(place) = section
                .list_mut(self)
                .iter_mut()
                .find(|place| place.id == id)
            {
                if place.hidden {
                    return false;
                }
                place.hidden = true;
                return true;
            }
        }
        false
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        for section in Section::ALL {
            if let Some(place) = section
                .list_mut(self)
                .iter_mut()
                .find(|place| place.id == id)
            {
                if place.name == name {
                    return false;
                }
                place.name = name.to_owned();
                return true;
            }
        }
        false
    }

    pub fn move_path(&mut self, old: &Path, new: &Path) -> bool {
        let derived = label_for(old);
        let mut moved = false;
        for section in Section::ALL {
            for place in section.list_mut(self) {
                if place.path != old {
                    continue;
                }
                moved = true;
                if place.name == derived {
                    place.name = label_for(new);
                }
                place.path = new.to_path_buf();
                if let Some((kind @ ("folder" | "file"), _)) = place.id.split_once(':') {
                    place.id = format!("{kind}:{}", new.display());
                }
            }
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
        for section in Section::ALL {
            let list = section.list_mut(self);
            if let Some(at) = list.iter().position(|place| place.id == id) {
                return Some(list.remove(at));
            }
        }
        None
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
            mut favourites,
            mut locations,
            extra,
            skipped: _,
        } = parsed;
        // Resolved once for the whole load: every home-anchored builtin, adopted or
        // stored without a path, asks for the same home, and resolving it stats it.
        let home = crate::app::home_dir();
        self.extra = extra;
        for section in Section::ALL {
            let stored = match section {
                Section::Favourites => &mut favourites,
                Section::Locations => &mut locations,
            };
            let mut seen = BTreeSet::new();
            let mut list: Vec<Place> = Vec::new();
            for entry in stored.drain(..) {
                if let Some(place) = entry.resolve(home.as_deref()) {
                    // A later block wins over an earlier one with the same id, as views
                    // keep-last does: the hand edit closest to the end is the intent.
                    seen.insert(place.id.clone());
                    list.retain(|existing| existing.id != place.id);
                    list.push(place);
                }
            }
            for builtin in BUILTINS.iter().filter(|builtin| builtin.section == section) {
                if !seen.contains(builtin.id)
                    && let Some(place) = builtin.place_with(home.as_deref())
                {
                    list.push(place);
                }
            }
            *section.list_mut(self) = list;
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
    favourites: Vec<Stored>,
    locations: Vec<Stored>,
    extra: Vec<KdlNode>,
    /// `place` entries dropped for a value of the wrong type, counted for `open` to report.
    skipped: usize,
}

fn parse(text: &str) -> Result<Parsed, String> {
    // Sheath owns this file and writes it in one canonical shape. Read that shape directly
    // so a large saved sidebar does not pay the general KDL parser; anything outside the
    // shape (hand edits, extra nodes, odd escapes, malformed lines) takes the full parser
    // below, which keeps all its old semantics and errors.
    if let Some(parsed) = parse_canonical(text) {
        return Ok(parsed);
    }
    parse_kdl(text)
}

fn parse_kdl(text: &str) -> Result<Parsed, String> {
    let doc: KdlDocument = text.parse().map_err(|err: kdl::KdlError| err.to_string())?;
    let mut parsed = Parsed::default();
    for node in doc.nodes() {
        match node.name().value() {
            // A second block of the same kind merges into the first rather than replacing
            // it: hand-edits and merges duplicate blocks, and only the last block's places
            // showing is corruption wearing a plan.
            "favourites" => {
                let (stored_places, skipped) = stored(node);
                parsed.favourites.extend(stored_places);
                parsed.skipped += skipped;
            }
            "locations" => {
                let (stored_places, skipped) = stored(node);
                parsed.locations.extend(stored_places);
                parsed.skipped += skipped;
            }
            _ => parsed.extra.push(node.clone()),
        }
    }
    Ok(parsed)
}

/// The exact header `render` writes before the KDL document.
const HEADER: &str = "// The sidebar's places, in the order they are shown. Sheath owns this file:\n\
                      // a place is its id, and `path` and `name` override what the app derives.\n";

/// Reads the canonical file `render` writes: header, then `favourites` and `locations` blocks
/// whose only children are `place` nodes with the field order and KDL formatting the
/// formatter emits. Returns None for anything else, so the caller uses the full KDL parser.
fn parse_canonical(text: &str) -> Option<Parsed> {
    let lines = text.strip_prefix(HEADER)?.split_terminator('\n');
    let mut parsed = Parsed::default();
    let mut section: Option<Section> = None;
    for line in lines {
        if section.is_none() {
            if line.is_empty() {
                continue;
            }
            let (section_now, empty) = match line {
                "favourites {" => (Section::Favourites, false),
                "favourites {}" => (Section::Favourites, true),
                "locations {" => (Section::Locations, false),
                "locations {}" => (Section::Locations, true),
                _ => return None,
            };
            if !empty {
                section = Some(section_now);
            }
            continue;
        }
        let current = section?;
        if line.is_empty() {
            continue;
        }
        if line == "}" {
            section = None;
            continue;
        }
        let rest = line.strip_prefix("    place ")?;
        let stored = parse_canonical_place(rest)?;
        match current {
            Section::Favourites => parsed.favourites.push(stored),
            Section::Locations => parsed.locations.push(stored),
        }
    }
    if section.is_some() {
        return None;
    }
    Some(parsed)
}

fn parse_canonical_place(line: &str) -> Option<Stored> {
    let (id, mut rest) = take_canonical_string(line)?;
    let mut path = None;
    let mut name = None;
    let mut hidden = false;
    let mut saw_hidden = false;
    while !rest.is_empty() {
        rest = rest.strip_prefix(' ')?;
        if rest.is_empty() {
            return None;
        }
        let (key, after_key) = rest.split_once('=')?;
        let tail = match key {
            "path" => {
                if path.is_some() {
                    return None;
                }
                let (value, tail) = take_canonical_string(after_key)?;
                path = Some(PathBuf::from(value));
                tail
            }
            "name" => {
                if name.is_some() {
                    return None;
                }
                let (value, tail) = take_canonical_string(after_key)?;
                name = Some(value);
                tail
            }
            "hidden" => {
                if saw_hidden {
                    return None;
                }
                saw_hidden = true;
                let tail = after_key.strip_prefix("#true")?;
                hidden = true;
                tail
            }
            _ => return None,
        };
        if !tail.is_empty() && !tail.starts_with(' ') {
            return None;
        }
        rest = tail;
    }
    Some(Stored {
        id,
        path,
        name,
        hidden,
    })
}

/// Reads one canonical value: a quoted KDL string with the formatter's escapes, or a plain
/// ASCII identifier. Returns the text and the remainder after it.
fn take_canonical_string(input: &str) -> Option<(String, &str)> {
    if let Some(rest) = input.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((index, ch)) = chars.next() {
            match ch {
                '"' => return Some((out, &rest[index + 1..])),
                '\\' => {
                    let (_, escaped) = chars.next()?;
                    out.push(match escaped {
                        '\\' => '\\',
                        '"' => '"',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'b' => '\u{08}',
                        'f' => '\u{0c}',
                        _ => return None,
                    });
                }
                ch if ch.is_control() => return None,
                other => out.push(other),
            }
        }
        None
    } else {
        let end = input.find([' ', '=']).unwrap_or(input.len());
        let token = &input[..end];
        if !is_canonical_bare(token) {
            return None;
        }
        Some((token.to_owned(), &input[end..]))
    }
}

/// A conservative subset of KDL's identifiers: enough for builtin ids and ordinary names,
/// while anything unusual falls back to the full parser.
fn is_canonical_bare(token: &str) -> bool {
    if token.is_empty()
        || token.as_bytes()[0].is_ascii_digit()
        || matches!(token, "inf" | "-inf" | "nan" | "true" | "false" | "null")
    {
        return false;
    }
    token.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'_' | b'-' | b':' | b'.' | b'+' | b'%' | b'@')
    })
}

/// The places a `favourites`/`locations` block names, with how many `place` entries were
/// dropped instead: an entry whose id, path or name is not text, or whose `hidden` is not a
/// boolean, is skipped whole rather than read as absent/`false` (which would show a place
/// the file hid, under a name the file never gave).
fn stored(node: &KdlNode) -> (Vec<Stored>, usize) {
    let mut places = Vec::new();
    let mut skipped = 0;
    for child in node
        .children()
        .into_iter()
        .flat_map(|kids| kids.nodes())
        .filter(|child| child.name().value() == "place")
    {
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
    (places, skipped)
}

fn render(places: &Places) -> String {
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
        node.set_children(children);
        doc.nodes_mut().push(node);
    }
    doc.autoformat();
    format!(
        "// The sidebar's places, in the order they are shown. Sheath owns this file:\n\
         // a place is its id, and `path` and `name` override what the app derives.\n\
         {doc}"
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

    type StoredShape = (String, Option<PathBuf>, Option<String>, bool);
    type ParsedShape = (Vec<StoredShape>, Vec<StoredShape>, usize, usize);

    fn parsed_shape(parsed: &Parsed) -> ParsedShape {
        let shape = |stored: &[Stored]| {
            stored
                .iter()
                .map(|place| {
                    (
                        place.id.clone(),
                        place.path.clone(),
                        place.name.clone(),
                        place.hidden,
                    )
                })
                .collect::<Vec<StoredShape>>()
        };
        (
            shape(&parsed.favourites),
            shape(&parsed.locations),
            parsed.extra.len(),
            parsed.skipped,
        )
    }

    fn assert_canonical_parity(places: &Places) {
        let text = render(places);
        let fast = parse_canonical(&text).expect("canonical render takes the fast path");
        let full = parse_kdl(&text).expect("canonical render parses with KDL");
        assert_eq!(parsed_shape(&fast), parsed_shape(&full));
        assert_eq!(parsed_shape(&parse(&text).unwrap()), parsed_shape(&full));
    }

    #[test]
    fn canonical_fast_path_matches_kdl_for_render_output() {
        let mut places = Places::default();
        assert_canonical_parity(&places);
        places.favourites.push(Place {
            id: "home".to_owned(),
            name: builtin("home").unwrap().name.to_owned(),
            icon: builtin("home").unwrap().icon,
            path: PathBuf::from("/home/you"),
            hidden: false,
        });
        places.favourites.push(Place {
            id: "folder:/tmp/a b".to_owned(),
            name: "A name\nwith \"quotes\"\\and\ttabs".to_owned(),
            icon: icon_for("folder:/tmp/a b"),
            path: PathBuf::from("/tmp/a b\\path"),
            hidden: true,
        });
        places.locations.push(Place {
            id: "folder:/tmp/caf\u{e9}".to_owned(),
            name: "Caf\u{e9} \u{2603}".to_owned(),
            icon: icon_for("folder:/tmp/caf\u{e9}"),
            path: PathBuf::from("/tmp/caf\u{e9}"),
            hidden: false,
        });
        places.locations.push(Place {
            id: "volume:1A2B-3C4D".to_owned(),
            name: "Backup".to_owned(),
            icon: &icons::DRIVE,
            path: PathBuf::from("/run/media/you/Backup"),
            hidden: true,
        });
        assert_canonical_parity(&places);
    }

    #[test]
    fn noncanonical_input_falls_back_to_the_full_parser() {
        let extra = "favourites {\n    place home\n}\ncustom 1\nlocations {\n    place \"folder:/tmp/x\" path=123\n}\n";
        assert!(parse_canonical(extra).is_none());
        let parsed = parse(extra).unwrap();
        assert_eq!(parsed.favourites.len(), 1);
        assert_eq!(parsed.extra.len(), 1);
        assert_eq!(parsed.skipped, 1);
        let canonical = format!("{HEADER}{extra}");
        assert!(
            parse_canonical(&canonical).is_none(),
            "extra nodes fall back"
        );
    }

    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_places_parse_canonical() {
        for count in [1_000usize, 5_000, 10_000] {
            let mut places = Places::default();
            for index in 0..count {
                let place = Place {
                    id: format!("folder:/home/you/projects/project-{index}/sub"),
                    name: format!("Project {index}"),
                    icon: icon_for("folder:/home/you/projects"),
                    path: PathBuf::from(format!("/home/you/projects/project-{index}/sub")),
                    hidden: index % 7 == 0,
                };
                if index % 2 == 0 {
                    places.favourites.push(place);
                } else {
                    places.locations.push(place);
                }
            }
            let text = render(&places);
            let median = |mut samples: Vec<f64>| {
                samples.sort_by(f64::total_cmp);
                samples[samples.len() / 2]
            };
            let mut old = Vec::new();
            let mut new = Vec::new();
            for _ in 0..7 {
                let at = std::time::Instant::now();
                std::hint::black_box(parse_kdl(&text).unwrap());
                old.push(at.elapsed().as_secs_f64() * 1e3);
                let at = std::time::Instant::now();
                std::hint::black_box(parse(&text).unwrap());
                new.push(at.elapsed().as_secs_f64() * 1e3);
            }
            let old = median(old);
            let new = median(new);
            println!(
                "perf_places_parse_canonical {count} places: old {old:.3} ms, fast {new:.3} ms ({:.1}x)",
                old / new
            );
        }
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
}
