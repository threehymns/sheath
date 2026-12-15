//! Startup benchmarks, part three: the scan-worker benches that outgrew
//! `perf_startup_b.rs` (see `perf_startup.rs` for the launch checks). Ignored
//! by default.
//!
//! ```sh
//! cargo test --release perf_entry_read -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_sort_rows_index -- --ignored --nocapture --test-threads=1
//! ```

use crate::app::Entry;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// Reading a folder builds one `Entry` per row on the scan worker, before the first frame
// can show any of them: every row's kind text, permission string, name key and dates are
// formed there. The timed loop is that read (`Entry::read` over a fresh `read_dir`, the
// per-entry half of `Scan::read` without its sort) over a folder built once outside the
// timed region, so the median is what forming 20k rows costs. The assertions before it pin
// the known kinds and image flags — mixed-case extensions included — so a faster read has
// to offer the same rows.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_entry_read() {
    const COUNT: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..COUNT {
        let ext = match i % 3 {
            0 => "txt",
            1 => "png",
            _ => "weird",
        };
        std::fs::write(root.join(format!("file{i:05}.{ext}")), "x").unwrap();
    }
    std::fs::write(root.join("UPPER.TXT"), "x").unwrap();
    std::fs::write(root.join("PHOTO.PNG"), "x").unwrap();
    std::fs::write(root.join("blob.WeIrD"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("file00000.txt"), root.join("link-to-text")).unwrap();
    let expected = COUNT + 3 + usize::from(cfg!(unix));
    let read_rows = |root: &std::path::Path| -> Vec<Entry> {
        crate::vfs::read_dir(root)
            .unwrap()
            .flatten()
            .filter_map(|item| Entry::read(&item))
            .collect()
    };
    let rows = read_rows(root);
    assert_eq!(rows.len(), expected, "every fixture row reads back");
    let by_name = |name: &str| {
        rows.iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("the {name} row reads back"))
    };
    let text = by_name("file00000.txt");
    assert_eq!(text.kind(), "Text document");
    assert!(!text.is_image);
    let png = by_name("file00001.png");
    assert_eq!(png.kind(), "PNG image");
    assert!(png.is_image);
    let weird = by_name("file00002.weird");
    assert_eq!(weird.kind(), "WEIRD file");
    assert!(!weird.is_image);
    assert_eq!(by_name("UPPER.TXT").kind(), "Text document");
    assert!(!by_name("UPPER.TXT").is_image);
    assert_eq!(by_name("PHOTO.PNG").kind(), "PNG image");
    assert!(by_name("PHOTO.PNG").is_image);
    assert_eq!(by_name("blob.WeIrD").kind(), "WEIRD file");
    assert!(!by_name("blob.WeIrD").is_image);
    #[cfg(unix)]
    {
        let link = by_name("link-to-text");
        assert!(link.is_symlink);
        assert_eq!(link.kind(), "Alias");
        assert!(!link.is_image);
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        let rows = read_rows(root);
        black_box(rows.len());
        black_box(rows.iter().map(|entry| entry.kind().len()).sum::<usize>());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(rows.len(), expected);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_entry_read Entry::read loop: median {median:.3} ms per scan of {expected} entries \
         ({:.0} ns/entry)",
        median * 1e6 / expected as f64
    );
}

// The landing sort of a fresh scan (`sort_rows` in `Scan::read`): at 20,000 and 100,000 rows
// the sort itself, not a header click's worker round-trip, is the startup work. The name
// column pays a collation per comparison and the size column is a scalar compare, so the
// pair says how much of the time is moving whole entries versus comparing their fields.
// Each rep rebuilds the shuffled rows outside the timer; the median of 21 is reported.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_sort_rows_index() {
    use crate::app::Entry;
    use crate::app::listing::sort_rows;
    use rune_kit::SortDir;

    fn shuffled(count: usize) -> Vec<String> {
        let mut names: Vec<String> = (0..count).map(|i| format!("file{i}.txt")).collect();
        // Deterministic xorshift shuffle, so runs are comparable without a rand dependency.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in (1..names.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = (state % (i as u64 + 1)) as usize;
            names.swap(i, j);
        }
        names
    }

    fn rows(names: &[String]) -> Vec<Entry> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut entry = Entry::fixture(name, false);
                entry.size = (i as u64).wrapping_mul(2_654_435_761) % 1_000_003;
                entry
            })
            .collect()
    }

    for count in [20_000usize, 100_000] {
        let names = shuffled(count);
        for column in ["name", "size"] {
            let mut warm = rows(&names);
            sort_rows(&mut warm, column, SortDir::Ascending, false);
            black_box(&warm[0].name);
            let mut samples = Vec::with_capacity(21);
            for _ in 0..21 {
                let mut entries = rows(&names);
                let at = Instant::now();
                sort_rows(&mut entries, column, SortDir::Ascending, false);
                samples.push(at.elapsed().as_secs_f64() * 1e3);
                black_box(&entries[0].name);
                black_box(&entries[entries.len() - 1].name);
            }
            eprintln!(
                "perf_sort_rows_index sort_rows {column} {count}: median {:.2} ms (reps=21)",
                median_ms(&mut samples)
            );
        }
    }
}
