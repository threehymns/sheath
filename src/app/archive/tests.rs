use super::read::{archived_preview_bytes, read_entry_bounded};
use crate::app::{PREVIEW_LIMIT, Preview};
use std::fs::File;
use std::io::Write;

use super::*;

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("sheath-{}-{name}", std::process::id()))
}

#[test]
fn an_entry_past_the_limit_is_refused_from_its_declared_size() {
    let zip_path = temp("bounded.zip");
    {
        let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        writer
            .start_file("big.bin", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&[7u8; 100]).unwrap();
        writer.finish().unwrap();
    }
    let refused = read_entry_bounded(&zip_path, "big.bin", 10)
        .expect_err("a 100-byte entry does not fit a 10-byte limit");
    assert!(refused.contains("larger"), "{refused}");
    assert_eq!(
        read_entry_bounded(&zip_path, "big.bin", 100).unwrap().len(),
        100,
        "at the limit it reads whole"
    );
    std::fs::remove_file(&zip_path).ok();

    let tar_path = temp("bounded.tar");
    {
        let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(100);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "big.bin", &[7u8; 100][..])
            .unwrap();
        builder.finish().unwrap();
    }
    let refused = read_entry_bounded(&tar_path, "big.bin", 10)
        .expect_err("a 100-byte tar entry does not fit a 10-byte limit");
    assert!(refused.contains("larger"), "{refused}");
    std::fs::remove_file(&tar_path).ok();
}

#[test]
fn an_archived_text_preview_is_refused_from_its_listed_size() {
    let zip_path = temp("preview-helper.zip");
    {
        let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        writer
            .start_file("notes.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"hello\n").unwrap();
        writer.finish().unwrap();
    }
    assert!(
        matches!(
            archived_preview_bytes(&zip_path, "notes.txt", PREVIEW_LIMIT + 1),
            Some(Preview::TooLarge)
        ),
        "past the preview limit the listed size alone refuses the entry"
    );
    assert!(
        matches!(
            archived_preview_bytes(&zip_path, "notes.txt", 6),
            Some(Preview::Text(text)) if text == "hello\n"
        ),
        "within the limit the entry previews as its bytes"
    );
    assert!(
        archived_preview_bytes(&zip_path, "gone.txt", 6).is_none(),
        "an entry that is no longer there previews nothing"
    );
    std::fs::remove_file(&zip_path).ok();
}

// Benchmarks for the archive index scans. Fixtures are built before any timing, and
// nothing asserts here: run `--release` and compare the printed medians.
//
// cargo test --release perf_archive_children_20k \
//   perf_archive_search_nomatch_100k perf_archive_lookup_tail_100k \
//   -- --ignored --nocapture --test-threads=1

fn bench_zip(name: &str, names: impl Iterator<Item = String>) -> PathBuf {
    let path = temp(name);
    let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for entry in names {
        writer.start_file(entry, options).unwrap();
        writer.write_all(b"x").unwrap();
    }
    writer.finish().unwrap();
    path
}

fn bench_median(label: &str, calls: usize, samples: usize, mut each: impl FnMut() -> usize) {
    std::hint::black_box(each());
    let mut ms: Vec<f64> = Vec::with_capacity(samples);
    for _ in 0..samples {
        let at = std::time::Instant::now();
        let mut total = 0usize;
        for _ in 0..calls {
            total += each();
        }
        std::hint::black_box(total);
        ms.push(at.elapsed().as_secs_f64() * 1e3 / calls as f64);
    }
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "perf_archive {label:<28} median {:.4} ms/call (n={samples}, {calls} calls/sample)",
        ms[ms.len() / 2]
    );
}

#[test]
#[ignore]
fn perf_archive_children_20k() {
    // 200 folders of 100 files: the folder asked about holds 100 of the 20k entries.
    let path = bench_zip(
        "bench-children.zip",
        (0..200)
            .flat_map(|folder| (0..100).map(move |file| format!("d{folder:03}/f{file:03}.txt"))),
    );
    let archive = Archive::open(path.clone(), String::new()).unwrap();
    assert_eq!(archive.children("d000"), 100);
    bench_median("children(d000) of 20k", 50, 7, || archive.children("d000"));
    std::fs::remove_file(&path).ok();
}

#[test]
#[ignore]
fn perf_archive_search_nomatch_100k() {
    let path = bench_zip(
        "bench-search.zip",
        (0..100_000).map(|index| format!("f{index:06}.txt")),
    );
    let archive = Archive::open(path.clone(), String::new()).unwrap();
    assert!(archive.search("zzzznomatch", 10, true).entries.is_empty());
    bench_median("search nomatch of 100k", 5, 7, || {
        archive.search("zzzznomatch", 10, true).entries.len()
    });
    std::fs::remove_file(&path).ok();
}

#[test]
#[ignore]
fn perf_archive_lookup_tail_100k() {
    let path = bench_zip(
        "bench-lookup.zip",
        (0..100_000).map(|index| format!("f{index:06}.txt")),
    );
    let archive = Archive::open(path.clone(), String::new()).unwrap();
    let tail = "f099999.txt";
    assert_eq!(archive.size_of(tail), Some(1));
    bench_median("lookup tail of 100k", 200, 7, || {
        archive.source_of(tail).map_or(0, |source| source.len())
            + archive.size_of(tail).map_or(0, |size| size as usize)
    });
    std::fs::remove_file(&path).ok();
}

/// Manual benchmark: repeated same-file inner navigation on an unchanged
/// archive — retargeting the inner folder, the re-read `read_archive` runs
/// for the showing, and the immediate-children listing — over ZIP and
/// tar.gz fixtures of 20,000 entries. Fixtures are built and warmed up
/// outside the timed region; nothing asserts on timing here, compare the
/// printed medians between the base and fixed trees.
///
/// ```sh
/// cargo test --release perf_archive_reparse_20k -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_archive_reparse_20k() {
    fn reparse(path: &Path) {
        let mut archive = Archive::open(path.to_path_buf(), String::new()).unwrap();
        let mut beta = false;
        // Warm-up outside the timed region; the first read also spends the
        // fresh read `open` just made.
        for _ in 0..3 {
            beta = !beta;
            archive.inner = if beta { "beta".into() } else { "alpha".into() };
            archive.refresh_unless_fresh().unwrap();
            assert_eq!(archive.listing().len(), 10_000);
        }
        let label = if path.extension().is_some_and(|extension| extension == "gz") {
            "reparse tar.gz 20k"
        } else {
            "reparse zip 20k"
        };
        bench_median(label, 1, 5, || {
            beta = !beta;
            archive.inner = if beta { "beta".into() } else { "alpha".into() };
            archive.refresh_unless_fresh().unwrap();
            archive.listing().len()
        });
    }

    let zip_path = bench_zip(
        "bench-reparse.zip",
        ["alpha", "beta"].into_iter().flat_map(|folder| {
            (0..10_000).map(move |index| format!("{folder}/file{index:05}.txt"))
        }),
    );
    reparse(&zip_path);

    let tar_path = temp("bench-reparse.tar.gz");
    {
        let file = File::create(&tar_path).unwrap();
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(gz);
        for folder in ["alpha", "beta"] {
            for index in 0..10_000 {
                let mut header = tar::Header::new_gnu();
                header.set_size(1);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(
                        &mut header,
                        format!("{folder}/file{index:05}.txt"),
                        &b"x"[..],
                    )
                    .unwrap();
            }
        }
        builder.into_inner().unwrap().finish().unwrap();
    }
    reparse(&tar_path);

    std::fs::remove_file(&zip_path).ok();
    std::fs::remove_file(&tar_path).ok();
}

/// Times `write_entry` for one folder of 20,000 tiny entries in the archive
/// at `archive_path`, built by the caller outside the timed region. Each
/// sample extracts into a fresh folder and removes it again untimed, so
/// what the samples measure is the extraction alone.
fn bench_folder_extract(label: &str, archive_path: &Path) {
    if cfg!(debug_assertions) {
        eprintln!(
            "warning: perf_{label}_folder_extract_20k is running in a debug build \
             (debug_assertions); timings will be inflated — rerun with --release \
             for representative numbers"
        );
    }
    let archive = Archive::open(archive_path.to_path_buf(), String::new()).unwrap();
    let out_parent = temp(&format!("perf-{label}-folder-extract-out"));
    let _ = std::fs::remove_dir_all(&out_parent);
    std::fs::create_dir_all(&out_parent).unwrap();
    let mut samples = Vec::new();
    for sample in 0..3 {
        let out = out_parent.join(format!("sample{sample}"));
        let started = std::time::Instant::now();
        archive.write_entry("folder", &out).unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&out);
        std::fs::remove_dir_all(&out).unwrap();
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let _ = std::fs::remove_dir_all(&out_parent);
    eprintln!(
        "perf_{label}_folder_extract_20k (20000 tiny entries): median {median:.3} ms, \
         min {:.3} ms, max {:.3} ms ({} samples)",
        samples[0],
        samples[samples.len() - 1],
        samples.len()
    );
    std::hint::black_box(median);
}

/// Manual benchmark: extracting a ZIP folder of 20,000 tiny entries.
/// A reader restarted per entry re-parses the central directory every
/// time, so the folder extraction grows with the square of the count.
///
/// ```sh
/// cargo test --release perf_zip_folder_extract_20k -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_zip_folder_extract_20k() {
    let zip_path = temp("perf-zip-folder-extract.zip");
    {
        let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        for i in 0..20_000 {
            writer
                .start_file(
                    format!("folder/file{i:05}.txt"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
    }
    bench_folder_extract("zip", &zip_path);
    std::fs::remove_file(&zip_path).ok();
}

/// Manual benchmark, the control for `perf_zip_folder_extract_20k`:
/// extracting a tar folder of the same 20,000 tiny entries, read in one
/// pass over the archive.
///
/// ```sh
/// cargo test --release perf_tar_folder_extract_20k -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_tar_folder_extract_20k() {
    let tar_path = temp("perf-tar-folder-extract.tar");
    {
        let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
        for i in 0..20_000 {
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, format!("folder/file{i:05}.txt"), &b"x"[..])
                .unwrap();
        }
        builder.finish().unwrap();
    }
    bench_folder_extract("tar", &tar_path);
    std::fs::remove_file(&tar_path).ok();
}

#[test]
fn a_poll_reporting_change_and_gone_invalidates_the_parked_archive() {
    use crate::settings::Settings;
    use rune::text::TextSystem;
    use rune::{Env, Runtime};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn write_zip(path: &Path, entry: &str) {
        let mut writer = zip::ZipWriter::new(File::create(path).unwrap());
        writer
            .start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"same-size\n").unwrap();
        writer.finish().unwrap();
    }

    fn listed(app: &crate::app::App) -> Vec<String> {
        (0..app.listing.len())
            .filter_map(|index| app.listing.row(index))
            .map(|entry| entry.name.clone())
            .collect()
    }

    let dir = tempfile::tempdir().unwrap();
    let archive_path = dir.path().join("bundle.zip");
    write_zip(&archive_path, "folder/a.txt");
    let mut app = crate::app::App::open_with(dir.path().to_path_buf(), Settings::default());
    app.store = crate::config::Store::none();
    app.keybinds = crate::keybinds::Keybinds::defaults();
    app.recorders = crate::keybinds::Keybinds::recorders();
    app.inspector.set_open(app.config.inspector);
    app.views = crate::views::Views::default();
    app.rules = crate::rules::Rules::default();
    app.rule_error = None;
    app.reload();
    app.settle_scan();
    app.open_archive(archive_path.clone());
    assert_eq!(listed(&app), ["folder"]);

    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    let wake: rune::Waker = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    app.watch(wake);
    app.watch.settle();
    assert_eq!(
        app.watchers(),
        1,
        "the folder holding the archive is watched"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));
    wakes.store(0, Ordering::SeqCst);

    let mut rt = Runtime::with_text(
        app,
        crate::ui::view,
        (1180.0, 760.0),
        Env::new(true, 2.0),
        TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
    );
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);

    // One observation window, no poll in between: the archive is replaced (a
    // watcher change), then its folder is removed and recreated with the
    // replacement in it (the folder gone). Let both reach the watcher before
    // any frame drains them, so they land in a single poll.
    write_zip(&archive_path, "folder/b.txt");
    std::fs::remove_dir_all(dir.path()).unwrap();
    std::fs::create_dir_all(dir.path()).unwrap();
    write_zip(&archive_path, "folder/b.txt");

    // The parked entries' stamp is made to match the replacement exactly —
    // the state a size+mtime-only stamp (off Unix) is in after a replacement
    // that preserved both — so only the poll's invalidation can make the
    // reload that follows read the replacement instead of answering a.txt.
    {
        let parked = rt.state.archive.as_mut().expect("the archive is open");
        parked.stamp = file_stamp(&archive_path);
        assert!(
            parked.is_fresh(),
            "the stamp claims the replacement is fresh"
        );
    }

    for _ in 0..400 {
        if wakes.load(Ordering::SeqCst) >= 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        wakes.load(Ordering::SeqCst) >= 2,
        "the watcher reported both the change and the folder gone"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));

    rt.frame(0.1);
    assert!(
        rt.state.in_archive(),
        "the folder is there again, so the window stays in the archive"
    );
    assert_eq!(listed(&rt.state), ["folder"]);
    rt.state.open_id("f:folder");
    assert_eq!(
        listed(&rt.state),
        ["b.txt"],
        "the change in the same poll as gone still re-reads the replacement"
    );
}
