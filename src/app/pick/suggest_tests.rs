use super::*;
use crate::app::pick::Filter;
use std::fs;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

fn cache_with(dir: &TempDir, names: &[(&str, bool, bool)]) -> ListingCache {
    let fixed = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::open(dir.path())
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(fixed))
        .unwrap();
    let mtime = fs::metadata(dir.path()).unwrap().modified().unwrap();
    ListingCache {
        dir: dir.path().to_path_buf(),
        mtime: Some(mtime),
        names: names
            .iter()
            .map(|(name, dir, link)| CachedName {
                name: (*name).to_owned(),
                lower: name.to_lowercase(),
                dir: *dir,
                link: *link,
            })
            .collect(),
    }
}

fn texts(list: Vec<Suggestion>) -> Vec<String> {
    list.into_iter().map(|suggestion| suggestion.text).collect()
}

#[test]
fn top_eight_keeps_folder_exact_case_and_lowercase_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = cache_with(
        &dir,
        &[
            ("almanac", true, false),
            ("alpine", true, false),
            ("Almanac", true, false),
            ("Alpha", true, false),
            ("albatross.md", false, false),
            ("almanac.md", false, false),
            ("alpine.md", false, false),
            ("alps.md", false, false),
            ("Almanac.md", false, false),
            ("ALPINE.MD", false, false),
            (".alpine.md", false, false),
            ("alpine.txt", false, false),
        ],
    );
    let filter = [Filter::new("Markdown", vec!["*.md".to_owned()])];
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "al",
            Mode::Open,
            &filter,
            0,
            false,
            &mut cache,
        )),
        [
            format!("almanac{sep}"),
            format!("alpine{sep}"),
            format!("Almanac{sep}"),
            format!("Alpha{sep}"),
            "albatross.md".to_owned(),
            "almanac.md".to_owned(),
            "alpine.md".to_owned(),
            "alps.md".to_owned(),
        ],
        "folders first, exact case before folded, lowercase order, and only eight winners"
    );
}

#[test]
fn equal_lowercase_names_keep_their_folder_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = cache_with(
        &dir,
        &[
            ("ReadMe.txt", false, false),
            ("README.txt", false, false),
            ("readme.txt", false, false),
            ("realm.txt", false, false),
            ("Read.txt", false, false),
        ],
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "re",
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        )),
        [
            "readme.txt",
            "realm.txt",
            "Read.txt",
            "ReadMe.txt",
            "README.txt"
        ],
        "exact matches first, then equal lowercase names in listing order"
    );
}

#[test]
fn exact_hidden_and_filtered_names_still_follow_the_old_gates() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = cache_with(
        &dir,
        &[
            ("alpha", true, false),
            (".alpha.txt", false, false),
            ("alpha.txt", false, false),
        ],
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "alpha",
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        )),
        ["alpha.txt"],
        "the exact name alpha is not its own completion, but alpha.txt folds in"
    );
    let markdown = [Filter::new("Markdown", vec!["*.md".to_owned()])];
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "al",
            Mode::Open,
            &markdown,
            0,
            false,
            &mut cache,
        )),
        [format!("alpha{}", std::path::MAIN_SEPARATOR)],
        "an Open drops files outside the filter while keeping folders"
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "al",
            Mode::Folder,
            &[],
            0,
            false,
            &mut cache,
        )),
        [format!("alpha{}", std::path::MAIN_SEPARATOR)],
        "a Folder picker completes only folders"
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "al",
            Mode::Save,
            &[],
            0,
            false,
            &mut cache,
        )),
        [
            format!("alpha{}", std::path::MAIN_SEPARATOR),
            "alpha.txt".to_owned(),
        ],
        "a Save keeps files, while a hidden name needs a typed dot"
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            ".a",
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        )),
        [".alpha.txt"],
        "a typed dot still completes a hidden name"
    );
}

#[test]
fn non_ascii_names_fold_and_keep_exact_case_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = cache_with(
        &dir,
        &[
            ("Über.txt", false, false),
            ("über.md", false, false),
            ("Uber.txt", false, false),
        ],
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "Ü",
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        )),
        ["Über.txt", "über.md"],
        "a non-ASCII prefix folds and an exact-case match leads"
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_folder_ranks_as_a_folder() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    symlink(&target, dir.path().join("al-link")).unwrap();
    let mut cache = cache_with(
        &dir,
        &[("al-link", false, true), ("al-file.txt", false, false)],
    );
    assert_eq!(
        texts(suggestions(
            dir.path(),
            "al",
            Mode::Folder,
            &[],
            0,
            false,
            &mut cache,
        )),
        [format!("al-link{}", std::path::MAIN_SEPARATOR)],
        "a symlink to a folder completes as a folder, not a file"
    );
}

#[test]
fn top_eight_matches_the_full_sort_over_mixed_names() {
    let dir = tempfile::tempdir().unwrap();
    let stems = [
        "al",
        "alpha",
        "Alpha",
        "ALPINE",
        "alps",
        "Albatross",
        "almanac",
        "Almanac",
        ".alpha",
        ".ALPS",
        "beta",
        "Alpine",
    ];
    let mut owned = Vec::new();
    for i in 0..7 {
        for stem in stems {
            owned.push((format!("{stem}{i:02}.txt"), false, false));
            if i % 3 == 0 {
                owned.push((format!("{stem}{i:02}"), true, false));
            }
        }
    }
    let names: Vec<(&str, bool, bool)> = owned
        .iter()
        .map(|(name, dir, link)| (name.as_str(), *dir, *link))
        .collect();
    let mut cache = cache_with(&dir, &names);
    for base in ["al", "AL", ".a"] {
        let got = texts(suggestions(
            dir.path(),
            base,
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        ));
        let base_folded = base.to_lowercase();
        let mut old: Vec<(bool, &CachedName)> = cache
            .names
            .iter()
            .filter(|cached| {
                cached.name != base
                    && (cached.name.starts_with(base)
                        || starts_with_folded(&cached.name, &base_folded))
                    && (!cached.name.starts_with('.') || base.starts_with('.'))
            })
            .map(|cached| (cached.name.starts_with(base), cached))
            .collect();
        old.sort_by(|a, b| {
            (!a.1.dir, !a.0, a.1.lower.as_str()).cmp(&(!b.1.dir, !b.0, b.1.lower.as_str()))
        });
        old.truncate(LIMIT);
        let expected: Vec<String> = old
            .into_iter()
            .map(|(_, cached)| {
                completed_text("", &cached.name, cached.dir, std::path::MAIN_SEPARATOR)
            })
            .collect();
        assert_eq!(
            got, expected,
            "prefix `{base}` keeps the full sort's first eight"
        );
    }
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_completion_200k_synthetic() {
    use std::hint::black_box;

    let dir = tempfile::tempdir().unwrap();
    let mut cache = cache_with(&dir, &[]);
    cache.names = (0..200_000)
        .map(|i| {
            let name = format!("file{i:05}.txt");
            let lower = name.to_lowercase();
            CachedName {
                name,
                lower,
                dir: false,
                link: false,
            }
        })
        .collect();
    for prefix in ["f", "fi"] {
        black_box(suggestions(
            dir.path(),
            prefix,
            Mode::Open,
            &[],
            0,
            false,
            &mut cache,
        ));
    }
    let mut samples = Vec::with_capacity(20);
    for i in 0..20 {
        let prefix = if i % 2 == 0 { "f" } else { "fi" };
        let at = std::time::Instant::now();
        let list = suggestions(dir.path(), prefix, Mode::Open, &[], 0, false, &mut cache);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        black_box(list.len());
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "pick completion 200000 names f/fi alternating: {:.3} ms/keystroke",
        samples[samples.len() / 2]
    );
}
