//! Binary startup benchmark, ignored by default. It spawns the real `sheath` binary built
//! for this integration test (`CARGO_BIN_EXE_sheath`, which Cargo provides because the
//! `sheath` package names `default-run = "sheath"` with its binary at `src/main.rs`) with
//! `--version` -- a path that answers and exits before any window opens -- and reports the
//! median wall time over 21 spawns together with the binary's size, so a change that drops
//! code from the binary shows up in both numbers at once.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release --test perf_startup_binary perf_version_spawn \
//!     -- --ignored --nocapture --test-threads=1
//! ```

use std::process::Command;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_version_spawn() {
    const RUNS: usize = 21;
    let exe = env!("CARGO_BIN_EXE_sheath");
    let bytes = std::fs::metadata(exe)
        .expect("the sheath binary Cargo built for this test")
        .len();
    let mut samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let at = Instant::now();
        let output = Command::new(exe)
            .arg("--version")
            .output()
            .expect("spawn sheath --version");
        let elapsed_ms = at.elapsed().as_secs_f64() * 1e3;
        assert!(
            output.status.success(),
            "sheath --version failed: {output:?}"
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.starts_with("sheath "),
            "sheath --version printed {stdout:?}, not the version line"
        );
        samples.push(elapsed_ms);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_version_spawn sheath --version: median {median:.3} ms over {RUNS} spawns; \
         binary {bytes} bytes ({:.2} MiB)",
        bytes as f64 / (1024.0 * 1024.0)
    );
}
