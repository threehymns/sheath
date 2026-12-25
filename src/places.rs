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
        if self.is_volume() || crate::vfs::is_dir(&self.path) {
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
        for extra in &places.section_extra[section.index()] {
            children.nodes_mut().push(extra.clone());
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
