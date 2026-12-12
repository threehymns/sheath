use crate::app::Entry;
use crate::vfs as fs;
use rune_kit::SortDir;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::entry::compare_time;

/// Whether `name` holds `query`, ignoring case the way `name.to_lowercase().contains(&query)`
/// does (`query` arrives already lowercased, folded once per keystroke by the callers). A plain
/// ASCII name is compared byte by byte: a keystroke runs this on every row, and a lowercased
/// copy of each name costs more than the comparison. Anything else streams the name through
/// `char::to_lowercase`, the same expansion `str::to_lowercase` applies (`İ`
/// included), against the query's chars, so no row pays for a copy; a non-ASCII query
/// never fits a lowercased ASCII name, so those rows answer `false` straight away.
pub(super) fn contains_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        query.is_empty()
            || name
                .as_bytes()
                .windows(query.len())
                .any(|window| window.eq_ignore_ascii_case(query.as_bytes()))
    } else if name.is_ascii() {
        false
    } else {
        // Restarting from the name at each start keeps this allocation-free.
        let starts = lowered_chars(name).count();
        (0..starts).any(|start| {
            let mut lowered = lowered_chars(name).skip(start);
            query.chars().all(|want| lowered.next() == Some(want))
        })
    }
}

/// The same fold, for the start of a name: typeahead matches its first letters against every row.
pub(super) fn starts_with_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        name.len() >= query.len()
            && name.as_bytes()[..query.len()].eq_ignore_ascii_case(query.as_bytes())
    } else {
        let mut wanted = query.chars();
        query.is_empty()
            || (lowered_chars(name).all(|got| wanted.next() == Some(got))
                && wanted.next().is_none())
    }
}

/// `name` through `char::to_lowercase` with no copy: `name.to_lowercase()`'s chars.
fn lowered_chars(name: &str) -> impl Iterator<Item = char> + '_ {
    name.chars().flat_map(char::to_lowercase)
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

// How many entries a cached enumeration collects: four search pools' worth, so the walk cached
// beside an index (or, on the web, behind the whole search) stays bounded on a huge tree while
// covering far more than any one search returns. The walk stops at this cap and says so.
pub(super) const SUPPLEMENT_LIMIT: usize = SEARCH_LIMIT * 4;

#[derive(Default)]
pub(crate) struct Found {
    pub(crate) entries: Vec<Entry>,
    pub(crate) truncated: bool,
}

/// Every entry named like `query`, from `root` and the folders below it. Hidden names are
/// collected like any other; the caller filters the rows by the folder's `show_hidden`, the same
/// way it filters a plain listing. This per-keystroke walk is the shape `enumerate_below`'s
/// cache replaced on the web build; it stays for the bench that times that rewalk.
#[cfg(any(target_arch = "wasm32", test))]
#[allow(dead_code)]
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

/// One path below a folder, with the name and folder it was found under: everything a search
/// below the folder needs to match a query later, and nothing else. No size, dates or kind
/// strings — only the rows that survive the match are read back into full entries.
pub(crate) struct BelowEntry {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) relative: Option<String>,
}

pub(crate) struct BelowFound {
    pub(crate) entries: Vec<BelowEntry>,
    pub(crate) truncated: bool,
}

/// Every path below `root`, hidden and ignored names included, up to `SUPPLEMENT_LIMIT`:
/// the unfiltered enumeration the desktop search caches beside its index and the web search
/// caches per folder, matching each query against it in memory, so a keystroke never walks
/// the tree again. The walk stops at the cap and says so in `truncated`, and the paths come
/// back in the order a search below the folder sorts its matches: by the folder they were
/// found in, then by name.
///
/// This is the lightweight half of that walk. It reads each entry's type from the directory
/// itself and stats only symlinks (whose target decides whether the walk descends into them)
/// and entries whose type the directory did not say, so enumerating a tree costs a `stat` per
/// folder plus its links instead of one per path. The folder each entry was found in rides
/// down the stack instead of being recomputed from its path.
pub(super) fn enumerate_below(root: &Path) -> BelowFound {
    let mut entries = Vec::new();
    let mut truncated = false;
    let mut stack = vec![(root.to_path_buf(), None)];
    // A symlinked folder can point back at an ancestor, and the walk follows links so a
    // symlinked subfolder's contents are searchable: without this the same real folder would
    // be walked forever under ever longer link paths.
    let mut seen = std::collections::HashSet::new();
    while let Some((dir, relative)) = stack.pop() {
        if let Ok(real) = fs::canonicalize(&dir)
            && !seen.insert(real)
        {
            continue;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            let Some(descend) = descends(&item, &path) else {
                continue;
            };
            let name = item.file_name().to_string_lossy().into_owned();
            if descend {
                let below = match &relative {
                    None => name.clone(),
                    Some(folder) => format!("{folder}{}{name}", std::path::MAIN_SEPARATOR),
                };
                stack.push((path.clone(), Some(below)));
            }
            entries.push(BelowEntry {
                path,
                name,
                relative: relative.clone(),
            });
            if entries.len() >= SUPPLEMENT_LIMIT {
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
    BelowFound { entries, truncated }
}

/// Whether the walk descends into an entry: a folder, or a symlink whose target is one. The
/// type usually rides along in the directory read, so this stats only symlinks; an entry
/// whose type the directory did not say (`DT_UNKNOWN` on some filesystems) falls back to its
/// metadata, and an entry that cannot be statted at all is skipped, as the row read skipped
/// it. The `Ok(file_type)` branch does not stat, so it may include an entry that vanished
/// after the read, consuming a `SUPPLEMENT_LIMIT` slot in `enumerate_below`; such an entry
/// is dropped later, when a match is read back through `Entry::at`.
fn descends(item: &fs::DirEntry, path: &Path) -> Option<bool> {
    match item.file_type() {
        Ok(kind) if kind.is_symlink() => Some(target_is_dir(path)),
        Ok(kind) => Some(kind.is_dir()),
        Err(_) => {
            let meta = item.metadata().ok()?;
            if meta.file_type().is_symlink() {
                Some(target_is_dir(path))
            } else {
                Some(meta.is_dir())
            }
        }
    }
}

/// Whether a symlink's target is a folder. A dangling link, or one that cannot be statted,
/// has no folder to descend into.
fn target_is_dir(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_dir())
        .unwrap_or(false)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod perf_fold;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{SEARCH_LIMIT, contains_folded, enumerate_below, search_below};
    use std::fs;
    use std::hint::black_box;
    use std::time::Instant;

    /// Native proxy for the web build's search walk, and a lower bound on its cost there.
    ///
    /// The wasm `Finder::find` walks the whole tree again on every keystroke
    /// (`search_below` per keystroke); below, that shape is `search_below` once per query.
    /// Its replacement enumerates the tree once (`enumerate_below`) and matches each query
    /// against the cached names in memory with `contains_folded`, the shape the desktop
    /// supplement already uses. On native hardware the walk's per-entry `read_dir`/`stat`
    /// is cheaper than the web tree's per-folder full-list `children()` scan plus its
    /// linear `find` per entry metadata read, so native before-times understate the web
    /// cost; the in-memory matching half runs the same code on both targets.
    ///
    /// Operation counts on the web tree (N items, D folders walked, T entries visited,
    /// k keystrokes, M matches per keystroke): before ≈ k·(D+T)·N path compares — each
    /// folder's `children()` scan and each entry's metadata lookup are linear in N.
    /// After ≈ (D+T)·N compares for the one enumeration, then k·T in-memory folded-name
    /// compares and k·M linear finds from rebuilding each match's row (`Entry::at`), with
    /// k−1 of the (D+T)·N walks eliminated. Timings print both shapes' medians.
    #[test]
    #[ignore]
    fn perf_wasm_search_rewalks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let dirs = 100usize;
        let per_dir = 20usize;
        for d in 0..dirs {
            let folder = if d == 0 {
                root.to_path_buf()
            } else {
                let folder = root.join(format!("sub-{d:03}"));
                fs::create_dir_all(&folder).unwrap();
                folder
            };
            for i in 0..per_dir {
                let name = if i < 5 {
                    format!("notes-{i}.md")
                } else {
                    format!("file-{i:02}.txt")
                };
                fs::write(folder.join(name), "x").unwrap();
            }
        }
        // Entries the walk visits: every file plus each subfolder as a row of its parent.
        let total = dirs * per_dir + (dirs - 1);
        let queries = ["n", "no", "not", "note"];
        let k = queries.len();

        // The cached enumeration matches the per-keystroke walk row for row.
        let enumerated = enumerate_below(root);
        assert!(!enumerated.truncated, "the fixture fits under the cap");
        for query in queries {
            let walked = search_below(root, query, SEARCH_LIMIT);
            let key =
                |name: &str, relative: Option<&str>| format!("{}:{}", relative.unwrap_or(""), name);
            let mut walked_keys: Vec<String> = walked
                .entries
                .iter()
                .map(|entry| key(&entry.name, entry.relative.as_deref()))
                .collect();
            walked_keys.sort();
            let mut cached_keys: Vec<String> = enumerated
                .entries
                .iter()
                .filter(|entry| contains_folded(&entry.name, query))
                .map(|entry| key(&entry.name, entry.relative.as_deref()))
                .collect();
            cached_keys.sort();
            assert_eq!(walked_keys, cached_keys, "query {query}");
            assert!(!walked.truncated);
        }
        let matches = enumerated
            .entries
            .iter()
            .filter(|entry| contains_folded(&entry.name, "note"))
            .count();

        let median = |mut samples: Vec<f64>| {
            samples.sort_by(f64::total_cmp);
            samples[samples.len() / 2]
        };
        let _ = search_below(root, "note", SEARCH_LIMIT);

        // Before: one full walk per keystroke.
        let mut before = Vec::new();
        for _ in 0..5 {
            let at = Instant::now();
            for query in queries {
                black_box(search_below(root, query, SEARCH_LIMIT).entries.len());
            }
            before.push(at.elapsed().as_secs_f64() * 1e3);
        }
        // After: one enumeration, then in-memory matches per keystroke.
        let mut after = Vec::new();
        for _ in 0..5 {
            let at = Instant::now();
            let cached = enumerate_below(root);
            for query in queries {
                let hits = cached
                    .entries
                    .iter()
                    .filter(|entry| contains_folded(&entry.name, query))
                    .count();
                black_box(hits);
            }
            after.push(at.elapsed().as_secs_f64() * 1e3);
        }
        let before_ms = median(before);
        let after_ms = median(after);
        let walks = k * (dirs + total) * total;
        println!(
            "perf_wasm_search_rewalks native-proxy lower bound: D={dirs} T={total} N={total} \
             k={k} matches={matches}"
        );
        println!(
            "before_ms={before_ms:.3} after_ms={after_ms:.3} \
             speedup={:.2}x (native proxy; wasm before-cost is higher, see bench doc)",
            before_ms / after_ms
        );
        println!(
            "tree compares: before ~{walks} (k*(D+T)*N), after ~{} one enumeration + \
             per-keystroke in-memory name compares (k*T={}) + per-match row finds (k*M*N={})",
            (dirs + total) * total,
            k * total,
            k * matches * total,
        );
    }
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
