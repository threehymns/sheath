//! Manual benchmark: driving Extract through the headless runtime on a
//! 20,000-entry ZIP folder. Reports two numbers per sample: how long the
//! sheet submit itself takes (the frame that pressed Extract) and the total
//! time until the extraction has landed over subsequent frames. On a
//! synchronous extraction the two are the same; on a worker extraction the
//! submit only hands the plan over, so the submit stays at millisecond
//! scale while the total still covers the whole decompress-and-write.
//!
//! ```sh
//! cargo test --release perf_archive_extract_worker_20k -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::fs;
use std::io::Write;
use std::time::{Duration, Instant};

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_archive_extract_worker_20k() {
    if cfg!(debug_assertions) {
        eprintln!(
            "warning: perf_archive_extract_worker_20k is running in a debug build \
             (debug_assertions); timings will be inflated — rerun with --release \
             for representative numbers"
        );
    }
    let dir = fixture();
    let zip_path = dir.path().join("many.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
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
    let out_parent = dir.path().join("perf-out");
    fs::create_dir(&out_parent).unwrap();
    let last = "file19999.txt";
    let mut submits = Vec::new();
    let mut totals = Vec::new();
    for sample in 0..3 {
        let out = out_parent.join(format!("sample{sample}"));
        fs::create_dir(&out).unwrap();
        let mut app = app(&dir);
        app.open_archive(zip_path.clone());
        assert!(app.in_archive(), "the fixture opens as an archive");
        app.select_id("f:folder");
        let mut rt = runtime(app);
        rt.frame(0.0);

        let started = Instant::now();
        rt.state.begin_extract();
        rt.state
            .sheet
            .as_mut()
            .expect("the extract sheet opens")
            .edit
            .replace_text(out.display().to_string());
        rt.state.submit_sheet(&mut rune::Tx::default());
        submits.push(started.elapsed().as_secs_f64() * 1e3);

        // The extraction lands over subsequent frames: keep framing until
        // the folder's last member is on disk (with a generous ceiling so a
        // stuck extraction fails the bench instead of hanging it).
        let deadline = started + Duration::from_secs(300);
        while !out.join("folder").join(last).exists() {
            assert!(
                Instant::now() < deadline,
                "the extraction never landed: {:?}",
                rt.state.error
            );
            rt.frame(1.0 / 60.0);
        }
        totals.push(started.elapsed().as_secs_f64() * 1e3);
        assert_eq!(
            fs::read_dir(out.join("folder")).unwrap().count(),
            20_000,
            "every tiny entry landed"
        );
        std::hint::black_box(&out);
        fs::remove_dir_all(&out).unwrap();
    }
    fn median(samples: &mut [f64]) -> f64 {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }
    eprintln!(
        "perf_archive_extract_worker_20k (20000 tiny ZIP entries): \
         submit median {:.3} ms, total median {:.3} ms ({} samples)",
        median(&mut submits),
        median(&mut totals),
        submits.len()
    );
}
