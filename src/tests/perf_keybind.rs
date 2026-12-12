//! Frame-time benchmark for the Shortcuts settings page, ignored by default.
//!
//! ```sh
//! cargo test --release perf_keybind_page_build -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::time::Instant;

// The Shortcuts tab open: each frame rebuilds one recorder field per action. `invalidate`
// plays the part a state change would, since a direct state write alone does not re-run the
// view; only the frame that follows it is timed.
#[test]
#[ignore]
fn perf_keybind_page_build() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-keybinds");
    for _ in 0..10 {
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    }
    let mut samples = Vec::with_capacity(41);
    for _ in 0..41 {
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_keybind_page_build median_ms={:.3} p95_ms={:.3} samples={} actions={}",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
        samples.len(),
        rt.state.recorders.len()
    );
}
