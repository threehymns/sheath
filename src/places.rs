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
        // The index counts the places on screen, which is the volume-aware set `reorder`
        // and the sidebar both read (`is_available_on`): a listed but unmounted volume
        // holds a visible slot its stored path alone would not.
        let slots: Vec<usize> = section
            .list(self)
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_available_on(drives))
            .map(|(at, _)| at)
            .collect();
        self.insert_slots(section, index, paths, &slots)
    }

    /// Inserts into the visible slot list already probed by the sidebar. The stored place
    /// list can contain hidden or missing entries between visible rows, so `slots` maps each
    /// visible index to its underlying list index. Unhiding an existing hidden place removes
    /// it from that list first; any visible slot after it shifts down with the removal.
    pub fn insert_slots(
        &mut self,
        section: Section,
        index: usize,
        paths: &[PathBuf],
        slots: &[usize],
    ) -> bool {
        let mut slots = slots.to_vec();
        let mut fresh = Vec::new();
        for path in paths {
            if !crate::vfs::exists(path) || fresh.iter().any(|place: &Place| place.path == *path) {
                continue;
            }
            match self.find_path(path).cloned() {
                Some(place) if !place.hidden => continue,
                Some(mut place) => {
                    if let Some((removed_section, removed_at)) = self.take_at(&place.id)
                        && removed_section == section
                    {
                        for slot in &mut slots {
                            if *slot > removed_at {
                                *slot -= 1;
                            }
                        }
                    }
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
        let list = section.list_mut(self);
        let at = slots
            .get(index)
            .copied()
            .filter(|&slot| slot < list.len())
            .unwrap_or(list.len());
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

    fn take_at(&mut self, id: &str) -> Option<(Section, usize)> {
        for section in Section::ALL {
            let list = section.list_mut(self);
            if let Some(at) = list.iter().position(|place| place.id == id) {
                list.remove(at);
                return Some((section, at));
            }
        }
        None
    }

    pub fn reorder(&mut self, section: Section, from: usize, to: usize, drives: &Drives) -> bool {
        if from == to {
            return false;
        }
        let slots: Vec<usize> = section
            .list(self)
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_available_on(drives))
            .map(|(index, _)| index)
            .collect();
        self.reorder_slots(section, from, to, &slots)
    }

    /// Reorders the visible rows using the probe-derived slot list from the sidebar, without
    /// rechecking every stored place against the disk.
    pub fn reorder_slots(
        &mut self,
        section: Section,
        from: usize,
        to: usize,
        slots: &[usize],
    ) -> bool {
        if from == to || from >= slots.len() || to >= slots.len() {
            return false;
        }
        let places = section.list_mut(self);
        if slots.iter().any(|&slot| slot >= places.len()) {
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
    use crate::drives::Drive;

    fn place_at(path: &Path, hidden: bool) -> Place {
        let id = place_id(path);
        Place {
            name: label_for(path),
            icon: icon_for(&id),
            id,
            path: path.to_path_buf(),
            hidden,
        }
    }

    fn volume_place() -> Place {
        Place {
            id: "volume:stick".to_owned(),
            name: "Stick".to_owned(),
            icon: icon_for("volume:stick"),
            path: PathBuf::from("/nonexistent/old-stick"),
            hidden: false,
        }
    }

    fn listed_volume() -> Drives {
        Drives::fixed(vec![Drive {
            id: "volume:stick".to_owned(),
            name: "stick".to_owned(),
            device: "/dev/stick".to_owned(),
            mountpoint: None,
        }])
    }

    fn ids(places: &Places) -> Vec<&str> {
        places
            .places(Section::Favourites)
            .iter()
            .map(|place| place.id.as_str())
            .collect()
    }

    fn with_favourites(favourites: Vec<Place>) -> Places {
        Places {
            favourites,
            ..Places::default()
        }
    }

    #[test]
    fn reorder_slots_matches_visible_reorder_around_hidden_and_unavailable_places() {
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join("hidden");
        let alpha = dir.path().join("alpha");
        let second = dir.path().join("second");
        let third = dir.path().join("third");
        for path in [&hidden, &alpha, &second, &third] {
            std::fs::create_dir(path).unwrap();
        }
        let missing = dir.path().join("missing");
        let mut places = with_favourites(vec![
            place_at(&hidden, true),
            place_at(&missing, false),
            place_at(&alpha, false),
            volume_place(),
            place_at(&second, false),
            place_at(&third, false),
        ]);
        let drives = listed_volume();
        let slots: Vec<usize> = places
            .favourites
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_available_on(&drives))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(slots, [2, 3, 4, 5], "hidden and missing rows hold no slots");
        let expected = [
            place_at(&hidden, true).id,
            place_at(&missing, false).id,
            volume_place().id,
            place_at(&second, false).id,
            place_at(&third, false).id,
            place_at(&alpha, false).id,
        ];
        assert!(places.reorder_slots(Section::Favourites, 0, 3, &slots));
        assert_eq!(
            ids(&places),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert!(places.favourites[0].hidden, "the hidden place stays hidden");
        assert!(
            !places.reorder_slots(Section::Favourites, 0, 99, &slots),
            "an out-of-range visible slot does not move"
        );

        let mut fallback = with_favourites(vec![
            place_at(&hidden, true),
            place_at(&missing, false),
            place_at(&alpha, false),
            volume_place(),
            place_at(&second, false),
            place_at(&third, false),
        ]);
        assert!(fallback.reorder(Section::Favourites, 0, 3, &drives));
        assert_eq!(
            ids(&fallback),
            ids(&places),
            "cached and probed reorder agree"
        );
    }

    #[test]
    fn insert_slots_matches_probed_insert_with_hidden_and_volume_rows() {
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join("hidden");
        let alpha = dir.path().join("alpha");
        let second = dir.path().join("second");
        let added = dir.path().join("added");
        for path in [&hidden, &alpha, &second, &added] {
            std::fs::create_dir(path).unwrap();
        }
        let missing = dir.path().join("missing");
        let drives = listed_volume();
        let initial = || {
            with_favourites(vec![
                place_at(&hidden, true),
                place_at(&alpha, false),
                place_at(&missing, false),
                volume_place(),
                place_at(&second, false),
            ])
        };
        let mut places = initial();
        let slots: Vec<usize> = places
            .favourites
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_available_on(&drives))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(slots, [1, 3, 4]);
        assert!(places.insert_slots(Section::Favourites, 2, std::slice::from_ref(&added), &slots));
        let expected = [
            place_at(&hidden, true).id,
            place_at(&alpha, false).id,
            place_at(&missing, false).id,
            volume_place().id,
            place_at(&added, false).id,
            place_at(&second, false).id,
        ];
        assert_eq!(
            ids(&places),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );

        let mut fallback = initial();
        assert!(fallback.insert(
            Section::Favourites,
            2,
            std::slice::from_ref(&added),
            &drives
        ));
        assert_eq!(
            ids(&fallback),
            ids(&places),
            "cached and probed insert agree"
        );
    }

    #[test]
    fn insert_slots_shifts_after_unhiding_an_existing_place() {
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join("hidden");
        let alpha = dir.path().join("alpha");
        let second = dir.path().join("second");
        for path in [&hidden, &alpha, &second] {
            std::fs::create_dir(path).unwrap();
        }
        let drives = listed_volume();
        let initial = || {
            with_favourites(vec![
                place_at(&hidden, true),
                place_at(&alpha, false),
                place_at(&second, false),
            ])
        };
        let mut places = initial();
        let slots = [1, 2];
        assert!(places.insert_slots(
            Section::Favourites,
            1,
            std::slice::from_ref(&hidden),
            &slots
        ));
        let expected = [
            place_at(&alpha, false).id,
            place_at(&hidden, false).id,
            place_at(&second, false).id,
        ];
        assert_eq!(
            ids(&places),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert!(
            !places.favourites[1].hidden,
            "the hidden place is shown again"
        );

        let mut fallback = initial();
        assert!(fallback.insert(
            Section::Favourites,
            1,
            std::slice::from_ref(&hidden),
            &drives
        ));
        assert_eq!(
            ids(&fallback),
            ids(&places),
            "cached and probed unhide agree"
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
}
