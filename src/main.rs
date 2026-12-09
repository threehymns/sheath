#[cfg(not(target_arch = "wasm32"))]
fn main() {
    // `portal install`, `portal uninstall` and `--portal` never open a window; they answer and
    // are done.
    if let Some(status) = sheath::cli::run() {
        std::process::exit(status);
    }
    sheath::launch();
    // A picker window that closed carries the choice's status out of the process; every other
    // window leaves no status behind.
    if let Some(status) = sheath::pick_status() {
        std::process::exit(status);
    }
}

/// The browser's entry point: read the saved KDL files, then run the window. `wasm-bindgen`
/// exports it to the page, which awaits it after the module is ready.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn boot() {
    sheath::hydrate_web().await;
    sheath::launch();
}

/// A binary needs a `main` on every target; the page calls `boot` instead.
#[cfg(target_arch = "wasm32")]
fn main() {}
