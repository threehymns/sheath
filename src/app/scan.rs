use crate::app::Entry;
use crate::vfs as fs;
use rune_kit::SortDir;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::entry::compare_time;

/// Whether `name` holds `query`, ignoring case the way `name.to_lowercase().contains(&query)`
/// does. A plain ASCII name is compared against the lowercased query byte by byte: a keystroke
/// runs this on every row of the folder, and a lowercased copy of each name costs more than the
/// comparison does. Anything else takes the copy.
pub(super) fn contains_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        query.is_empty()
            || name
                .as_bytes()
                .windows(query.len())
                .any(|window| window.eq_ignore_ascii_case(query.as_bytes()))
    } else {
        name.to_lowercase().contains(query)
    }
}

/// The same fold, for the start of a name: typeahead matches its first letters against every row.
pub(super) fn starts_with_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        name.len() >= query.len()
            && name.as_bytes()[..query.len()].eq_ignore_ascii_case(query.as_bytes())
    } else {
        name.to_lowercase().starts_with(query)
    }
}

pub(super) struct Scan {
    pub(super) path: PathBuf,
    pub(super) entries: Vec<Entry>,
    pub(super) error: Option<String>,
    // Whether the rows came from an archive, so a read still in flight for the folder around it
    // cannot land over the archive's listing.
    pub(super) archived: bool,
    pub(super) keep: Option<String>,
    pub(super) sort: (String, SortDir),
    pub(super) folders_first: bool,
    // Whether `entries` were sorted by `sort` before landing. An archive's are not: they land
    // in directory order and `apply_scan` routes them through `sort_entries` like a header
    // click, so a big archive's name sort runs on the worker instead of the frame.
    pub(super) sorted: bool,
}

/// The fields of one row that a sort compares, borrowed or owned behind the same shape: the
/// synchronous sort borrows them from its entries, and the worker sort's snapshot owns them,
/// so both run this one comparator and can never drift into different orders.
pub(super) struct SortRow<'a> {
    pub(super) name: &'a str,
    pub(super) kind: &'a str,
    pub(super) is_dir: bool,
    pub(super) size: u64,
    pub(super) modified: Option<SystemTime>,
}

/// The order of two rows under one column: folders first when asked, then the column — the
/// kind's name tiebreak and the default (name) arm collate with `natural_cmp`, the size and
/// modified arms are scalar compares.
pub(super) fn compare_rows(
    a: &SortRow<'_>,
    b: &SortRow<'_>,
    column: &str,
    direction: SortDir,
    folders_first: bool,
) -> Ordering {
    let folders = if folders_first {
        b.is_dir.cmp(&a.is_dir)
    } else {
        Ordering::Equal
    };
    folders.then_with(|| {
        let order = match column {
            "kind" => a
                .kind
                .cmp(b.kind)
                .then_with(|| rune_kit::natural_cmp(a.name, b.name)),
            "size" => a.size.cmp(&b.size),
            "modified" => compare_time(a.modified, b.modified),
            _ => rune_kit::natural_cmp(a.name, b.name),
        };
        direction.apply(order)
    })
}

pub(crate) fn sort_rows(
    entries: &mut [Entry],
    column: &str,
    direction: SortDir,
    folders_first: bool,
) {
    entries.sort_by(|a, b| {
        compare_rows(
            &SortRow {
                name: &a.name,
                kind: a.kind(),
                is_dir: a.is_dir,
                size: a.size,
                modified: a.modified,
            },
            &SortRow {
                name: &b.name,
                kind: b.kind(),
                is_dir: b.is_dir,
                size: b.size,
                modified: b.modified,
            },
            column,
            direction,
            folders_first,
        )
    });
}

// How many matches a search below the folder collects before it stops walking.
pub(super) const SEARCH_LIMIT: usize = 5_000;

// How many entries the desktop supplement's cached enumeration collects: four search pools'
// worth, so the walk it caches beside an index stays bounded on a huge tree while covering far
// more than any one search returns.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const SUPPLEMENT_LIMIT: usize = SEARCH_LIMIT * 4;

#[derive(Default)]
pub(crate) struct Found {
    pub(crate) entries: Vec<Entry>,
    pub(crate) truncated: bool,
}

/// Every entry named like `query`, from `root` and the folders below it. Hidden names are
/// collected like any other; the caller filters the rows by the folder's `show_hidden`, the same
/// way it filters a plain listing. A browser tab has no filesystem to index, so this walk is its
/// whole search; on the desktop it supplements fff, whose walker never visits hidden or ignored
/// names, with the ones it missed.
pub(super) fn search_below(root: &Path, query: &str, limit: usize) -> Found {
    let mut entries = Vec::new();
    let mut truncated = false;
    let mut stack = vec![root.to_path_buf()];
    // A symlinked folder can point back at an ancestor, and the walk follows links so a
    // symlinked subfolder's contents are searchable: without this the same real folder would
    // be walked forever under ever longer link paths.
    let mut seen = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if let Ok(real) = fs::canonicalize(&dir)
            && !seen.insert(real)
        {
            continue;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let Some(mut entry) = Entry::read(&item) else {
                continue;
            };
            if entry.is_dir {
                stack.push(entry.path.clone());
            }
            if !contains_folded(&entry.name, query) {
                continue;
            }
            entry.relative = entry
                .path
                .strip_prefix(root)
                .ok()
                .and_then(|rest| rest.parent())
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_string_lossy().into_owned());
            // A name is only unique within its own folder, so a match from below carries the
            // folder it was found in. Without it two `notes.txt` rows would share one id, and
            // every action that resolves a row by id would take the first of them. Slashes
            // become colons, which keeps the id clear of the `/`-separated key paths Rune uses.
            if let Some(relative) = entry.relative.clone() {
                entry.id = super::entry::row_id(Some(&relative), &entry.name);
                entry.name_key = format!("name-{}", entry.id);
            }
            entries.push(entry);
            if entries.len() >= limit {
                truncated = true;
                break;
            }
        }
        if truncated {
            break;
        }
    }
    // The folder's own matches lead, then each folder below in path order.
    entries.sort_by(|a, b| {
        a.relative
            .as_deref()
            .unwrap_or("")
            .cmp(b.relative.as_deref().unwrap_or(""))
            .then_with(|| rune_kit::natural_cmp(&a.name, &b.name))
    });
    Found { entries, truncated }
}

/// Every entry below `root`, hidden and ignored names included, up to `SUPPLEMENT_LIMIT`:
/// the unfiltered enumeration behind [`search_below`] with an empty query, which the desktop
/// search caches beside its index and matches each query against in memory, so a keystroke
/// never walks the tree again. The walk stops at the cap and says so in `truncated`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn enumerate_below(root: &Path) -> Found {
    search_below(root, "", SUPPLEMENT_LIMIT)
}

impl Scan {
    pub(super) fn read(
        path: PathBuf,
        keep: Option<String>,
        sort: (String, SortDir),
        folders_first: bool,
    ) -> Scan {
        let mut entries = Vec::new();
        let mut error = None;
        match fs::read_dir(&path) {
            Ok(read) => {
                for item in read.flatten() {
                    if let Some(entry) = Entry::read(&item) {
                        entries.push(entry);
                    }
                }
            }
            Err(err) => {
                error = Some(format!("Couldn’t open {}: {err}", path.display()));
            }
        }
        sort_rows(&mut entries, &sort.0, sort.1, folders_first);
        Scan {
            path,
            entries,
            error,
            archived: false,
            keep,
            sort,
            folders_first,
            sorted: true,
        }
    }
}
