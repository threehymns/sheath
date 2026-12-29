//! A header-click sort of a big folder, run on a worker like a folder scan.
//!
//! Sorting by name (and by kind, whose tiebreak collates names) pays a locale collation per
//! comparison: at 20,000 rows that is ~286k collations and hundreds of milliseconds on the
//! frame that took the click. Above [`WORKER_THRESHOLD`] rows the click therefore enqueues
//! on `Latest` instead: the worker snapshots only the compared fields, sorts indices with
//! the same comparator the synchronous sort uses, and the landing poll applies the
//! permutation — guarded by generation, folder and sort, and a fingerprint of the rows the
//! snapshot was taken from, so a stale answer can never reorder a listing it was not
//! computed for. Below the threshold, and for the scalar size/modified columns at any size,
//! the sort stays synchronous: it is cheaper than the snapshot round-trip.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rune::{Latest, Waker};
use rune_kit::SortDir;

use super::Entry;
use super::listing::Listing;
use super::scan::{SortRow, compare_rows};

/// Rows past which a name/kind sort goes to the worker. `perf_sort_rows` on CI measures the
/// synchronous collation sort at ~4 ms at 2,000 rows and ~57 ms at 20,000 (vs ~7 ms for the
/// scalar size sort at 20,000): 2,000 keeps the snapshot-and-worker round-trip for listings
/// where the sync sort is at least a noticeable frame cost and growing superlinearly, while
/// smaller listings sort synchronously faster than a worker round-trip lands.
pub(super) const WORKER_THRESHOLD: usize = 2_000;

/// One row's compared fields, owned for the trip to the worker.
struct OwnedRow {
    name: String,
    kind: String,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
}

impl OwnedRow {
    fn row(&self) -> SortRow<'_> {
        SortRow {
            name: &self.name,
            kind: &self.kind,
            is_dir: self.is_dir,
            size: self.size,
            modified: self.modified,
        }
    }
}

fn snapshot(rows: &[Entry]) -> Vec<OwnedRow> {
    rows.iter()
        .map(|entry| OwnedRow {
            name: entry.name.clone(),
            kind: entry.kind().to_owned(),
            is_dir: entry.is_dir,
            size: entry.size,
            modified: entry.modified,
        })
        .collect()
}

/// The permutation `sort_rows` would produce, as indices into the rows as given. The sort is
/// stable and the indices start in order, so equal rows keep their relative order exactly as
/// sorting the entries themselves would leave them.
fn sorted_permutation(
    rows: &[OwnedRow],
    column: &str,
    direction: SortDir,
    folders_first: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..rows.len()).collect();
    indices.sort_by(|&a, &b| {
        compare_rows(
            &rows[a].row(),
            &rows[b].row(),
            column,
            direction,
            folders_first,
        )
    });
    indices
}

/// One set of rows the worker sorted: where each row landed, and the fingerprint of the rows
/// it was computed from.
struct Permutation {
    fingerprint: u64,
    indices: Vec<usize>,
}

/// A finished worker sort, with everything the landing guard checks.
pub(super) struct Sorted {
    generation: u64,
    path: PathBuf,
    archived: bool,
    sort: (String, SortDir),
    folders_first: bool,
    rows: Option<Permutation>,
    parked: Option<Permutation>,
}

/// The snapshot a worker sort starts from.
struct Job {
    generation: u64,
    path: PathBuf,
    archived: bool,
    sort: (String, SortDir),
    folders_first: bool,
    rows: Vec<OwnedRow>,
    rows_fingerprint: u64,
    parked: Option<Vec<OwnedRow>>,
    parked_fingerprint: Option<u64>,
}

fn run(job: Job) -> Sorted {
    let rows = Permutation {
        fingerprint: job.rows_fingerprint,
        indices: sorted_permutation(&job.rows, &job.sort.0, job.sort.1, job.folders_first),
    };
    let parked = job.parked.as_deref().map(|parked| Permutation {
        fingerprint: job
            .parked_fingerprint
            .expect("parked rows carry a fingerprint"),
        indices: sorted_permutation(parked, &job.sort.0, job.sort.1, job.folders_first),
    });
    Sorted {
        generation: job.generation,
        path: job.path,
        archived: job.archived,
        sort: job.sort,
        folders_first: job.folders_first,
        rows: Some(rows),
        parked,
    }
}

#[derive(Default)]
pub(super) struct Sorter {
    jobs: Latest<Sorted>,
    // Bumped by every request and every cancel, so an answer computed for a sort that has
    // since been superseded (by a newer click, a synchronous sort, or a navigation) is
    // dropped on landing even if `Latest` handed it over.
    generation: u64,
}

impl Sorter {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    /// Enqueues a worker sort of the listing's rows (and its parked rows, while a search
    /// shows its matches), snapshotting only the fields the sort compares.
    pub(super) fn request(
        &mut self,
        listing: &Listing,
        path: &Path,
        archived: bool,
        sort: (String, SortDir),
        folders_first: bool,
    ) {
        self.generation = self.generation.wrapping_add(1);
        let parked = listing.parked_rows();
        let job = Job {
            generation: self.generation,
            path: path.to_path_buf(),
            archived,
            sort,
            folders_first,
            rows_fingerprint: Listing::fingerprint(listing.rows()),
            rows: snapshot(listing.rows()),
            parked_fingerprint: parked.map(Listing::fingerprint),
            parked: parked.map(snapshot),
        };
        self.jobs.request(job, run);
    }

    pub(super) fn take(&mut self) -> Option<Sorted> {
        self.jobs.take()
    }

    /// Drops every pending answer and retires its generation: a navigation, or the
    /// synchronous sort that supersedes a worker one.
    pub(super) fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.jobs.cancel();
    }

    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.jobs.is_pending()
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }
}

/// Lands each set's permutation on the listing, falling back to a synchronous sort of that
/// set when its permutation is rejected. Returns whether either set landed.
fn apply_permutations(
    listing: &mut Listing,
    sort: &(String, SortDir),
    folders_first: bool,
    rows_permutation: Option<&Permutation>,
    parked_permutation: Option<&Permutation>,
) -> bool {
    let mut landed = false;
    if let Some(permutation) = parked_permutation {
        if !listing.reorder_parked(&permutation.indices) {
            listing.sort(sort, folders_first);
        }
        landed = true;
    }
    if let Some(permutation) = rows_permutation {
        if !listing.reorder_rows(&permutation.indices) {
            listing.sort_shown(sort, folders_first);
        }
        landed = true;
    }
    landed
}

impl super::App {
    /// Lands a finished worker sort: applies its permutations where the rows they were
    /// computed from are still the rows on screen, then rebuilds the shown order the way
    /// the synchronous sort's following filter does, and asks for the focused row's reveal
    /// the click already owed. A superseded, moved-on or re-rowed sort lands nothing.
    pub(super) fn land_sort(&mut self) -> bool {
        let Some(sorted) = self.sorter.take() else {
            return false;
        };
        // The generations, the folder, and the sort asked for must all still be the ones
        // this answer was computed for — the same guards a landing scan checks, plus the
        // generation a superseded request retires.
        if sorted.generation != self.sorter.generation()
            || sorted.path != self.cwd
            || sorted.archived != self.in_archive()
            || sorted.sort != self.sort
            || sorted.folders_first != self.config.folders_first
        {
            return false;
        }
        // Each set lands only if it is still the set a snapshot was taken from, matched by
        // fingerprint against either snapshot: the filter the click ran refetches the shown
        // search rows in between (retiring only the shown set's permutation, never the
        // parked one's), and a search starting or clearing in between merely moves the
        // folder's rows between the two sets without changing them.
        let matching = |fingerprint: u64| {
            [&sorted.rows, &sorted.parked]
                .into_iter()
                .flatten()
                .find(|permutation| permutation.fingerprint == fingerprint)
        };
        let rows_permutation = matching(Listing::fingerprint(self.listing.rows()));
        let parked_permutation = self
            .listing
            .parked_rows()
            .and_then(|rows| matching(Listing::fingerprint(rows)));
        if !apply_permutations(
            &mut self.listing,
            &sorted.sort,
            sorted.folders_first,
            rows_permutation,
            parked_permutation,
        ) {
            return false;
        }
        self.apply_filter();
        self.reveal_focused();
        true
    }

    #[cfg(test)]
    pub(crate) fn settle_sort(&mut self) {
        while self.sorter.is_pending() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.land_sort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::scan::sort_rows;
    use crate::settings::Settings;
    use std::path::PathBuf;

    fn fixture_rows() -> Vec<Entry> {
        // Shuffled-ish names with numeric runs, both kinds present, sizes that disagree
        // with the name order: every column has something to get wrong.
        let mut names: Vec<String> = (0..300).map(|i| format!("file{i}.txt")).collect();
        names.reverse();
        names.rotate_left(7);
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut entry = Entry::fixture(name, i % 17 == 0);
                entry.size = ((i * 37) % 101) as u64;
                entry
            })
            .collect()
    }

    fn installed(rows: &[Entry], permutation: &[usize]) -> Vec<String> {
        permutation
            .iter()
            .map(|&index| rows[index].name.clone())
            .collect()
    }

    #[test]
    fn a_worker_permutation_sorts_exactly_like_the_synchronous_sort() {
        for column in ["name", "kind", "size", "modified"] {
            for (direction, folders_first) in [
                (SortDir::Ascending, true),
                (SortDir::Descending, true),
                (SortDir::Ascending, false),
                (SortDir::Descending, false),
            ] {
                let rows = fixture_rows();
                let mut synchronous = fixture_rows();
                sort_rows(&mut synchronous, column, direction, folders_first);

                let owned = snapshot(&rows);
                let permutation = sorted_permutation(&owned, column, direction, folders_first);
                assert_eq!(
                    installed(&rows, &permutation),
                    synchronous
                        .iter()
                        .map(|entry| entry.name.clone())
                        .collect::<Vec<_>>(),
                    "{column} {direction:?} folders_first={folders_first}"
                );
            }
        }
    }

    #[test]
    fn a_failed_parked_permutation_still_lands_the_shown_rows() {
        let mut listing = Listing::default();
        listing.adopt(vec![
            Entry::fixture("folder-b", false),
            Entry::fixture("folder-a", false),
        ]);
        listing.apply(
            "match",
            Some(crate::app::Found {
                entries: vec![
                    Entry::fixture("shown-b", false),
                    Entry::fixture("shown-a", false),
                ],
                truncated: false,
            }),
            &crate::rules::Rules::default(),
            false,
        );
        let sort = ("name".to_owned(), SortDir::Ascending);
        let parked_bad = Permutation {
            fingerprint: 0,
            indices: vec![0],
        };
        let rows_good = Permutation {
            fingerprint: 0,
            indices: vec![1, 0],
        };
        assert!(apply_permutations(
            &mut listing,
            &sort,
            false,
            Some(&rows_good),
            Some(&parked_bad),
        ));
        let parked: Vec<&str> = listing
            .parked_rows()
            .unwrap()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            parked,
            ["folder-a", "folder-b"],
            "the parked fallback sorted the folder rows"
        );
        let shown: Vec<&str> = (0..listing.len())
            .filter_map(|index| listing.row(index))
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            shown,
            ["shown-a", "shown-b"],
            "the shown rows still took their permutation"
        );
    }

    #[test]
    fn a_big_name_sort_click_returns_before_the_worker_lands_and_then_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
        app.settle_scan();
        // Past the threshold, shuffled by construction (reverse numeric order).
        let names: Vec<String> = (0..WORKER_THRESHOLD + 1)
            .map(|i| format!("file{}.txt", WORKER_THRESHOLD - i))
            .collect();
        let rows: Vec<Entry> = names
            .iter()
            .map(|name| Entry::fixture(name, false))
            .collect();
        app.listing.adopt(rows);
        app.sort = ("name".to_owned(), SortDir::Ascending);
        let before = names.clone();

        app.sort_entries();
        app.apply_filter();
        let shown: Vec<String> = (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .map(|entry| entry.name.clone())
            .collect();
        assert_eq!(
            shown, before,
            "the click itself did not sort on this thread"
        );

        app.settle_sort();
        let shown: Vec<String> = (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .map(|entry| entry.name.clone())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_by(|a, b| rune_kit::natural_cmp(a, b));
        assert_eq!(shown, sorted, "the landed permutation sorted the rows");
        assert_eq!(app.cwd, PathBuf::from(dir.path()));
    }
}
