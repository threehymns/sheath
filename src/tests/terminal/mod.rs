//! Tests for the terminal pane, grouped by what each one checks: the pane's own numbers, the cell
//! it measures, the frame it paints, the shell behind it, and the tables the cell-filling
//! characters come from.
//!
//! The modules that drive a real shell or libghostty directly follow the `terminal` feature:
//! without it there is no engine to spawn, and building one just for the tests would put Zig
//! back on the path of a plain `cargo test`. The pane's own state, its measured cell and the
//! shape tables need no shell, so they run on every build.

mod box_drawing;
#[cfg(feature = "terminal")]
mod capabilities;
#[cfg(feature = "terminal")]
mod images;
#[cfg(feature = "terminal")]
mod integration;
mod metrics;
#[cfg(feature = "terminal")]
mod mouse;
#[cfg(feature = "terminal")]
mod osc;
mod paint;
#[cfg(all(
    feature = "terminal",
    not(feature = "text-renderer"),
    not(target_arch = "wasm32")
))]
mod paint_errors;
mod pane;
#[cfg(feature = "terminal")]
mod shell;
#[cfg(feature = "terminal")]
mod wide;

#[cfg(all(
    feature = "terminal",
    not(feature = "text-renderer"),
    not(target_arch = "wasm32")
))]
mod perf;
#[cfg(all(feature = "terminal", not(target_arch = "wasm32")))]
mod perf_prompt_scan;

#[cfg(all(feature = "terminal", not(target_arch = "wasm32")))]
mod perf_search;
