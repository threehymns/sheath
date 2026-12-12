//! Names the one build shape the pane's `cfg`s cannot spell short: a real engine, which is
//! the `ghostty` feature on a target that can run a shell. Without it the pane is the web
//! build's stub (a notice instead of a shell), whatever the target, so the `cfg`s read
//! `has_engine` where they used to read `not(target_arch = "wasm32")`.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(has_engine)");
    let ghostty = std::env::var_os("CARGO_FEATURE_GHOSTTY").is_some();
    let target = std::env::var("TARGET").unwrap_or_default();
    if ghostty && !target.starts_with("wasm32") {
        println!("cargo::rustc-cfg=has_engine");
    }
}
