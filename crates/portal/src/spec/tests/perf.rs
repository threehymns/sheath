//! `save_files` latency bench: one call resolves a whole `SaveFiles` request, so the timed
//! region is one call each. Two folders: an empty one, where no name collides; and one
//! holding every requested name and its `(1)` variant, where each name must be numbered
//! to `(2)`. Both cases assert the answer keeps the request's order before reporting.

use super::super::*;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_portal_save_files() {
    let names: Vec<PathBuf> = (0..5_000)
        .map(|index| PathBuf::from(format!("file-{index}.txt")))
        .collect();
    let mut pass = |folder: &Path| {
        let at = Instant::now();
        let saved = save_files(folder, &names).unwrap();
        let elapsed = at.elapsed().as_secs_f64() * 1e3;
        black_box(&saved);
        (elapsed, saved)
    };

    let empty = tempfile::tempdir().unwrap();
    let expected: Vec<PathBuf> = names.iter().map(|name| empty.path().join(name)).collect();
    // Untimed warm-up: the folder listing and allocator have run once.
    for _ in 0..2 {
        black_box(pass(empty.path()).0);
    }
    let mut samples: Vec<f64> = Vec::new();
    for _ in 0..20 {
        let (elapsed, saved) = pass(empty.path());
        assert_eq!(
            saved, expected,
            "the no-collision answer keeps the request's order"
        );
        samples.push(elapsed);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_portal_save_files: no-collision median {median:.2} ms over {} passes of {} names, samples {samples:?}",
        samples.len(),
        names.len()
    );

    let crowded = tempfile::tempdir().unwrap();
    for (index, name) in names.iter().enumerate() {
        std::fs::write(crowded.path().join(name), b"").unwrap();
        std::fs::write(
            crowded.path().join(format!("file-{index} (1).txt")),
            b"",
        )
        .unwrap();
    }
    let expected_numbered: Vec<PathBuf> = (0..names.len())
        .map(|index| crowded.path().join(format!("file-{index} (2).txt")))
        .collect();
    for _ in 0..2 {
        black_box(pass(crowded.path()).0);
    }
    let mut samples: Vec<f64> = Vec::new();
    for _ in 0..20 {
        let (elapsed, saved) = pass(crowded.path());
        assert_eq!(
            saved, expected_numbered,
            "the collision answer keeps the request's order, numbered past the held variants"
        );
        samples.push(elapsed);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_portal_save_files: collision median {median:.2} ms over {} passes of {} names, samples {samples:?}",
        samples.len(),
        names.len()
    );
}
