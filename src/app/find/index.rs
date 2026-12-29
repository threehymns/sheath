//! The fff index behind a recursive search: built on a worker, then queried
//! synchronously per keystroke for the ranked hits.

use std::path::{Path, PathBuf};

use fff_search::{
    FilePicker, FilePickerOptions, FileSearchConfig, FuzzySearchOptions, GitRecencyConfig,
    MixedItemRef, PaginationArgs, QueryParser,
};

use super::supplement::Hit;

/// The walked folder and the picker fff keeps for it.
pub(super) struct Index {
    pub(super) root: PathBuf,
    // None when fff could not open the folder: nothing below it can be searched.
    pub(super) picker: Option<FilePicker>,
    // The build generation that produced it; pairs its supplement (see `Finder`).
    pub(super) generation: u64,
}

impl Index {
    /// Walks `root` and keeps the index, on the worker and not in the frame
    /// that typed the query.
    pub(super) fn read(root: PathBuf, generation: u64) -> Index {
        let picker = FilePicker::new(FilePickerOptions {
            base_path: root.to_string_lossy().into_owned(),
            // The app watches itself; reloads rebuild.
            watch: false,
            // Search anywhere, home folder and root included.
            enable_home_dir_scanning: true,
            enable_fs_root_scanning: true,
            // Symlinked subfolders are searchable, as on the web walk.
            follow_symlinks: true,
            // No recent-commit boost per rebuild (fff diffs ten commits); status stays, no off switch.
            git_recency: GitRecencyConfig {
                enabled: false,
                ..Default::default()
            },
            ..Default::default()
        })
        .ok()
        .and_then(|mut picker| picker.collect_files().ok().map(|_| picker));
        Index {
            root,
            picker,
            generation,
        }
    }

    pub(super) fn search(&self, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        let Some(picker) = &self.picker else {
            return (Vec::new(), false);
        };
        let parsed = QueryParser::new(FileSearchConfig).parse(query);
        let found = picker.fuzzy_search_mixed(
            &parsed,
            None,
            FuzzySearchOptions {
                max_threads: 0,
                pagination: PaginationArgs { offset: 0, limit },
                ..Default::default()
            },
        );
        let truncated = found.total_matched > found.items.len();
        let mut hits = Vec::with_capacity(found.items.len());
        for item in found.items {
            let relative = match item {
                MixedItemRef::File(file) => file.relative_path(picker),
                MixedItemRef::Dir(dir) => dir.relative_path(picker),
            };
            // A folder comes with the separator that marks a search for folders only.
            // Borrow the trimmed slices for the name, the folder and the joined
            // path: the only copies left are the owned strings `Hit` carries.
            let relative = relative.trim_end_matches(['/', '\\']);
            let name = relative
                .rsplit(['/', '\\'])
                .next()
                .expect("a split yields one part")
                .to_owned();
            let folder = Path::new(relative)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_string_lossy().into_owned());
            hits.push(Hit {
                path: self.root.join(relative),
                name,
                relative: folder,
            });
        }
        (hits, truncated)
    }
}
