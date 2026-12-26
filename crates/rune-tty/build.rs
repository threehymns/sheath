fn main() {
    println!("cargo::rustc-check-cfg=cfg(has_engine)");
    let ghostty = std::env::var_os("CARGO_FEATURE_GHOSTTY").is_some();
    let target = std::env::var("TARGET").unwrap_or_default();
    if ghostty && !target.starts_with("wasm32") {
        println!("cargo::rustc-cfg=has_engine");
    }
}
