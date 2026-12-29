//! The picker's cached selection answer and mirror: counts and names follow selection, filter,
//! folder, and reload changes, and typed text skips the selection mirror.

use super::support::request;
use crate::app::pick::{Filter, Mode, Pick, Request};
use crate::tests::helpers::*;
use std::hint::black_box;
use std::time::Instant;

#[test]
fn cached_answer_and_mirror_follow_selection_filter_and_reload_changes() {
    let dir = fixture();
    let mut app = app(&dir);
    let filters = vec![
        Filter::new("Markdown", vec!["*.md".to_owned()]),
        Filter::new("Documents", vec!["*.pdf".to_owned()]),
    ];
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Open,
        multiple: true,
        filters,
        ..request(Mode::Open, true)
    }));
    app.choose_pick_filter(2);
    app.select_all();

    let expected: Vec<_> = app
        .listing
        .selected_rows()
        .filter(|entry| !entry.is_dir)
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(app.pick_answer(), expected);
    assert_eq!(app.pick_answer_len(), expected.len());
    assert!(app.sync_pick_name());
    let names: Vec<String> = expected
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(app.pick_name().text, names.join(", "));

    // A filter change reuses no stale file list.
    app.choose_pick_filter(0);
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);
    assert_eq!(app.pick_answer_len(), 1);
    app.choose_pick_filter(1);
    assert!(app.pick_answer().is_empty());
    assert_eq!(app.pick_answer_len(), 0);
    app.choose_pick_filter(2);
    assert_eq!(app.pick_answer(), expected);
    assert_eq!(app.pick_answer_len(), expected.len());

    // A selection change updates the count, paths, and mirror.
    app.select_id("f:notes.md");
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);
    assert_eq!(app.pick_answer_len(), 1);
    assert!(app.sync_pick_name());
    assert_eq!(app.pick_name().text, "notes.md");

    // A reload changes the listing version and invalidates the cached selection names.
    std::fs::write(dir.path().join("added.txt"), "new").unwrap();
    app.reload();
    app.settle_scan();
    app.select_all();
    let fresh: Vec<_> = app
        .listing
        .selected_rows()
        .filter(|entry| !entry.is_dir)
        .map(|entry| entry.path.clone())
        .collect();
    assert!(fresh.iter().any(|path| path.ends_with("added.txt")));
    assert_eq!(app.pick_answer(), fresh);
    assert_eq!(app.pick_answer_len(), fresh.len());
    app.sync_pick_name();
    let fresh_names: Vec<String> = fresh
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(app.pick_name().text, fresh_names.join(", "));
}

#[test]
fn cached_folder_multi_answer_and_mirror_follow_the_folders_chosen() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("beta")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, true)));
    app.reload();
    app.settle_scan();
    app.select_all();

    assert_eq!(
        app.pick_answer(),
        [dir.path().join("alpha"), dir.path().join("beta")]
    );
    assert_eq!(app.pick_answer_len(), 2);
    assert!(app.sync_pick_name());
    assert_eq!(app.pick_name().text, "alpha, beta");

    app.select_id("f:notes.md");
    assert_eq!(app.pick_answer(), [dir.path().to_path_buf()]);
    assert_eq!(app.pick_answer_len(), 1);
    app.sync_pick_name();
    assert!(app.pick_name().text.is_empty());
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_selection_cache() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, true)));
    app.select_all();
    app.sync_pick_name();
    assert_eq!(app.pick_answer_len(), 20_000);

    let mut sync = Vec::new();
    let mut count = Vec::new();
    let mut paths = Vec::new();
    let mut old_paths = Vec::new();
    for _ in 0..9 {
        let at = Instant::now();
        let changed = black_box(app.sync_pick_name());
        sync.push(at.elapsed().as_secs_f64() * 1e3);
        assert!(!changed);
        let at = Instant::now();
        black_box(app.pick_answer_len());
        count.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        let answer = black_box(app.pick_answer());
        paths.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(answer.len(), 20_000);
        let at = Instant::now();
        let old: Vec<std::path::PathBuf> = app
            .listing
            .selected_rows()
            .filter(|entry| !entry.is_dir)
            .map(|entry| entry.path.clone())
            .collect();
        let names: Vec<String> = old
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        black_box(names.join(", "));
        old_paths.push(at.elapsed().as_secs_f64() * 1e3);
    }
    for (label, samples) in [
        ("cached sync_pick_name", &mut sync),
        ("cached pick_answer_len", &mut count),
        ("pick_answer paths (Accept/tests)", &mut paths),
        ("old scan+names loop", &mut old_paths),
    ] {
        samples.sort_by(f64::total_cmp);
        println!(
            "{label}: {:.3} ms median (20k selected)",
            samples[samples.len() / 2]
        );
    }
}

#[test]
fn typed_text_skips_the_selection_mirror_and_answers_the_typed_path() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, true)));
    app.select_all();
    app.sync_pick_name();
    assert!(!app.pick_name().text.is_empty());

    app.pick_name().text = "notes.md".to_owned();
    assert!(
        !app.sync_pick_name(),
        "typed text is not replaced by the selection mirror"
    );
    assert_eq!(app.pick_name().text, "notes.md");
    assert_eq!(app.pick_answer(), [dir.path().join("notes.md")]);
    assert_eq!(app.pick_answer_len(), 1);
}
