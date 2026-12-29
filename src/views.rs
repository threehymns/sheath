//! What each folder was left showing. Machine-owned state in the state directory, capped at
//! `LIMIT` folders and ignored when it cannot be read.

use crate::app::Layout;
use crate::config;
use crate::rules::{Resolved, SortKey};
use kdl::{KdlDocument, KdlEntry, KdlNode};
use rune_kit::SortDir;
use std::path::{Path, PathBuf};

pub const FILE: &str = "views.kdl";

const LIMIT: usize = 200;

#[derive(Default)]
pub struct Views {
    state: config::State,
    entries: Vec<(PathBuf, Resolved)>,
}

impl Views {
    pub fn load() -> Views {
        Views::open(config::State::load(FILE))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Views {
        Views::open(config::State::at(path))
    }

    fn open(state: config::State) -> Views {
        let mut views = Views {
            state,
            ..Views::default()
        };
        let Some(text) = views.state.read() else {
            return views;
        };
        match parse(&text) {
            Ok(entries) => views.entries = entries,
            Err(err) => views
                .state
                .fail(&format!("{err}. Folders open with their defaults.")),
        }
        views
    }

    pub fn error(&self) -> Option<&str> {
        self.state.error()
    }

    pub fn get(&self, path: &Path) -> Resolved {
        self.entries
            .iter()
            .find(|(remembered, _)| remembered == path)
            .map(|(_, state)| *state)
            .unwrap_or_default()
    }

    /// Follows a folder that moved, so the next visit still opens the way it was left.
    pub fn move_path(&mut self, old: &Path, new: &Path) {
        if old == new {
            return;
        }
        let mut moved_at = Vec::new();
        for (index, (path, _)) in self.entries.iter_mut().enumerate() {
            let Ok(rest) = path.strip_prefix(old) else {
                continue;
            };
            // `join` with an empty rest appends a trailing slash, which a later move would
            // carry into the saved path; the moved folder itself is exactly `new`.
            *path = if rest.as_os_str().is_empty() {
                new.to_path_buf()
            } else {
                new.join(rest)
            };
            moved_at.push(index);
        }
        if moved_at.is_empty() {
            return;
        }
        // A stale record already holding the destination would shadow the moved one on the
        // next visit (`get` reads the first match), so each moved path keeps only its newest
        // moved entry.
        let moved_paths: Vec<(PathBuf, usize)> = moved_at
            .iter()
            .map(|&index| (self.entries[index].0.clone(), index))
            .collect();
        let mut at = 0;
        self.entries.retain(|(path, _)| {
            let keep = moved_paths
                .iter()
                .find(|(moved, _)| moved == path)
                .is_none_or(|(_, last)| *last == at);
            at += 1;
            keep
        });
        self.save();
    }

    pub fn set(&mut self, path: &Path, state: Resolved) {
        self.entries.retain(|(remembered, _)| remembered != path);
        self.entries.push((path.to_path_buf(), state));
        if self.entries.len() > LIMIT {
            self.entries.remove(0);
        }
        self.save();
    }

    fn save(&mut self) {
        self.state.write(&render(&self.entries));
    }
}

fn render(entries: &[(PathBuf, Resolved)]) -> String {
    let mut doc = KdlDocument::new();
    for (path, state) in entries {
        let mut node = KdlNode::new("folder");
        node.push(KdlEntry::new(path.to_string_lossy().into_owned()));
        let mut children = KdlDocument::new();
        if let Some(layout) = state.layout {
            let mut child = KdlNode::new("layout");
            child.push(KdlEntry::new(layout.as_str()));
            children.nodes_mut().push(child);
        }
        if let Some(sort) = state.sort {
            let mut child = KdlNode::new("sort");
            child.push(KdlEntry::new(sort.as_str()));
            children.nodes_mut().push(child);
        }
        if let Some(direction) = state.direction {
            let mut child = KdlNode::new("direction");
            child.push(KdlEntry::new(match direction {
                SortDir::Ascending => "ascending",
                SortDir::Descending => "descending",
            }));
            children.nodes_mut().push(child);
        }
        if let Some(show_hidden) = state.show_hidden {
            let mut child = KdlNode::new("show-hidden");
            child.push(KdlEntry::new(show_hidden));
            children.nodes_mut().push(child);
        }
        node.set_children(children);
        doc.nodes_mut().push(node);
    }
    doc.autoformat();
    format!("// What each folder was left showing. Sheath owns this file.\n{doc}")
}

fn parse(text: &str) -> Result<Vec<(PathBuf, Resolved)>, String> {
    let doc: KdlDocument = text.parse().map_err(|err: kdl::KdlError| err.to_string())?;
    let mut entries = Vec::new();
    for node in doc.nodes() {
        if node.name().value() != "folder" {
            continue;
        }
        let Some(path) = node.get(0).and_then(|entry| entry.as_string()) else {
            continue;
        };
        let mut state = Resolved::default();
        for child in node.children().into_iter().flat_map(|kids| kids.nodes()) {
            let value = child.get(0).and_then(|entry| entry.as_string());
            match (child.name().value(), value) {
                ("layout", Some(value)) => state.layout = Layout::from_str(value).or(state.layout),
                ("sort", Some(value)) => state.sort = SortKey::from_column(value).or(state.sort),
                ("direction", Some("ascending")) => state.direction = Some(SortDir::Ascending),
                ("direction", Some("descending")) => state.direction = Some(SortDir::Descending),
                ("show-hidden", _) => {
                    if let Some(show_hidden) = child.get(0).and_then(|entry| entry.as_bool()) {
                        state.show_hidden = Some(show_hidden);
                    }
                }
                _ => {}
            }
        }
        // A folder named twice keeps its last entry, as `set` keeps the newest: `get`
        // reads the first match, so a stale duplicate ahead of the current one would win.
        let path = PathBuf::from(path);
        entries.retain(|(remembered, _)| remembered != &path);
        entries.push((path, state));
    }
    // The cap `set` enforces one push at a time, enforced whole here: a file that grew past
    // it (hand-edited, merged) loads only its newest `LIMIT` folders. `drain` drops the
    // oldest in one shift rather than one `remove(0)` per entry, which a large file would
    // turn into quadratic work.
    if entries.len() > LIMIT {
        entries.drain(..entries.len() - LIMIT);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_typed_duplicate_show_hidden_keeps_the_earlier_value() {
        let parsed =
            parse("folder \"/tmp\" {\n    show-hidden #true\n    show-hidden \"yes\"\n}\n")
                .unwrap();
        assert_eq!(
            parsed[0].1.show_hidden,
            Some(true),
            "a wrong-typed duplicate must not clear the earlier valid value"
        );
        let parsed = parse("folder \"/tmp\" {\n    show-hidden 1\n}\n").unwrap();
        assert_eq!(parsed[0].1.show_hidden, None);
    }

    #[test]
    fn a_duplicate_folder_keeps_its_last_entry_and_parse_trims_to_the_limit() {
        let parsed = parse(
            "folder \"/tmp\" {\n    layout \"grid\"\n}\n\
             folder \"/tmp\" {\n    layout \"list\"\n}\n",
        )
        .unwrap();
        assert_eq!(parsed.len(), 1, "one entry per folder");
        assert_eq!(
            parsed[0].1.layout,
            Some(Layout::List),
            "the last word for the folder wins"
        );

        let mut text = String::new();
        for index in 0..(LIMIT + 5) {
            text.push_str(&format!("folder \"/tmp/{index}\"\n"));
        }
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.len(), LIMIT, "trimmed to the cap on load");
        assert_eq!(
            parsed.first().map(|(path, _)| path.as_path()),
            Some(Path::new("/tmp/5")),
            "the oldest five fell off, as set() drops the oldest"
        );
    }

    #[test]
    fn a_move_keeps_moved_records_over_stale_ones_and_keeps_the_new_path_exact() {
        let dir = tempfile::tempdir().unwrap();
        let mut views = Views::at(dir.path().join(FILE));
        let old = Path::new("/tmp/old");
        let new = Path::new("/tmp/new");
        let grid = Resolved {
            layout: Some(Layout::Grid),
            ..Resolved::default()
        };
        let listing = Resolved {
            layout: Some(Layout::List),
            ..Resolved::default()
        };
        // A stale record for the destination sits ahead of the moved folder's record.
        views.entries.push((new.to_path_buf(), listing));
        views.entries.push((old.to_path_buf(), grid));
        views.entries.push((old.join("child"), grid));

        views.move_path(old, new);

        assert_eq!(views.get(new).layout, Some(Layout::Grid));
        assert_eq!(views.get(&new.join("child")).layout, Some(Layout::Grid));
        assert_eq!(
            views.entries.iter().filter(|(path, _)| path == new).count(),
            1,
            "one record per folder after the move"
        );
        assert!(
            views.entries.iter().any(|(path, _)| path == new),
            "the moved folder is stored without a trailing slash"
        );
        let reloaded = Views::at(dir.path().join(FILE));
        assert_eq!(reloaded.get(new).layout, Some(Layout::Grid));
        assert!(reloaded.error().is_none(), "the saved file loads cleanly");
    }
}
