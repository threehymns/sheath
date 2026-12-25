# Sheath

A file manager built with [Rune](https://github.com/anomalyco/rune).

## Run

Requires a recent stable Rust toolchain. The built-in terminal is opt-in (`--features terminal`)
and needs Zig 0.17 on `PATH`. `avar` is a terminal-only window and always needs Zig.

```sh
cargo run
cargo run -- ~/Downloads
cargo run -- README.md
cargo run --features terminal
cargo run -p avar -- ~/src
```

## File picker

The browser also works as a file picker. Chosen paths go to stdout, one per line, or
NUL-separated with `--print0`. Exit status is `0` for a choice, `1` for a cancel and `2` if the
picker could not run. `--multiple` allows a set; `--filter LABEL:GLOB,GLOB` adds a filter.

```sh
sheath --pick --in ~/Downloads
sheath --pick=save --in ~/Downloads --name report.pdf
sheath --pick=folder --in ~/Pictures
```

On Linux, `sheath portal install` writes the xdg-desktop-portal files and prints the line that
opts in; `sheath portal uninstall` removes them.

## Web build

The web build runs a browser demo. It needs the wasm target, Python 3.11+, and a
`wasm-bindgen-cli` matching the `wasm-bindgen` version in `Cargo.lock`.

```sh
rustup target add wasm32-unknown-unknown
version=$(awk -F'"' '/^name = "wasm-bindgen"$/{found=1; next} found && /^version = /{print $2; exit}' Cargo.lock)
cargo install wasm-bindgen-cli --version "$version" --locked
scripts/web
bun scripts/serve.js            # or: python3 -m http.server 8000 -d target/web
```

Serve the whole `target/web` folder, not `index.html` alone.

## Configuration

Settings and rules are in `config.kdl`, and keybinds in `keybinds.kdl`, in the config folder
(`SHEATH_CONFIG_DIR` overrides it). Remembered places are in `places.kdl` in the state folder
(`SHEATH_STATE_DIR` overrides it).
