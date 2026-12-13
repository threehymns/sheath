//! The launch-time font walk, timed in its own test binary so no other test in the process
//! can start the one-shot walk first. Ignored by default; run alone by exact name:
//!
//! ```sh
//! cargo test --release -p rune-tty --test perf_fonts_startup perf_fonts_spec_startup -- --ignored --nocapture --test-threads=1
//! ```

/// `spec()` at launch, then the explicit `start()` a deferred caller makes, timed to the
/// font generation landing. `spec_ms` is not the saving either way: spawning the walk is
/// cheap, and the walk itself is the cost deferred. Before the deferral `spec()` starts
/// the walk, so the generation reading after it races a walk already in flight and the
/// wait after `start()` is only what is left of it; after the deferral `spec()` starts
/// nothing, the generation after it is zero, and the wait after `start()` is the whole
/// walk, now paid only when a caller asks for a terminal (the standalone window at
/// launch, Sheath when its first pane opens).
///
/// The text renderer is cfg'd out: it resolves its fallback face synchronously in
/// `spec()` instead, which is a separate native-launch cost this bench does not time.
#[cfg(all(
    feature = "ghostty",
    not(feature = "text-renderer"),
    not(target_arch = "wasm32")
))]
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_fonts_spec_startup() {
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    let at = Instant::now();
    let (fonts, families) = rune_tty::fonts::spec();
    let spec_ms = at.elapsed().as_secs_f64() * 1e3;
    let generation_after_spec = rune_tty::fonts::generation();
    let at = Instant::now();
    rune_tty::fonts::start();
    while rune_tty::fonts::generation() == 0 && at.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let landing_ms = at.elapsed().as_secs_f64() * 1e3;
    black_box((fonts, families));
    println!(
        "perf_fonts_spec_startup spec_ms={spec_ms:.3} \
         generation_after_spec={generation_after_spec} \
         start_to_generation_ms={landing_ms:.3} generation_after_start={} emoji_present={}",
        rune_tty::fonts::generation(),
        rune_tty::fonts::emoji_face().is_some()
    );
}
