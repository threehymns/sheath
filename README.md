# Sheath

A file manager built with [Rune](https://github.com/anomalyco/rune) for its
views, layout, input, animation and rendering. It has a reorderable sidebar of places, a
breadcrumb path bar, a sortable file list or tile grid, folder and entry rules in its config,
live search of the folder and everything below it, an inspector with text and picture previews, and copy,
move, rename and trash operations.

## Run

Requires a recent stable Rust toolchain (edition 2024, built with 1.98) and a GPU adapter
(Metal, Vulkan or DX12). The built-in terminal is an opt-in Cargo feature, off by default, so a
plain build needs nothing else: `--features terminal` turns it on, and that build additionally
needs Zig 0.17 on `PATH` (or `$ZIG`), because the terminal pane builds Ghostty's VT core from a
pinned source tarball at build time. `avar` below always builds a terminal, so it always needs
Zig. The web build uses no terminal either way.

```sh
cargo run                        # start where you left off, or in your home folder the first time
cargo run -- ~/Downloads         # start somewhere else
cargo run -- README.md           # start beside a file, with it selected
cargo run --features terminal   # the same, with the built-in terminal pane (needs Zig)
```

`rune-tty` (`crates/rune-tty`) is the pane itself; `avar` (`crates/avar`) is a window that is
only that pane, with no file manager around it:

```sh
cargo run -p avar            # a shell in the folder you are in
cargo run -p avar -- ~/src   # ... or in another one
```

Arguments after `--` go to the app; Rune parses its own flags first. The framework is pinned
to a `dev` commit in `Cargo.toml`, so the first build fetches Rune from git and takes a while.

## File picker

The browser doubles as a file picker. `--pick` opens one window, prints the choice and exits,
which is all a script or a desktop portal needs:

```sh
sheath --pick --in ~/Downloads                          # one file
sheath --pick=save --in ~/Downloads --name report.pdf  # a name for a save
sheath --pick=folder --in ~/Pictures                    # the folder itself
```

Chosen paths go to stdout, one per line (`--print0` separates them with NULs, for names that
contain a newline). The exit status is `0` for a choice, `1` for a cancel and `2` when the
picker could not run. `--multiple` allows a set, and `--filter NAME:GLOB,GLOB` adds a filter
row whose non-matching files are drawn faint and left out of the answer. A picker writes no
state and changes nothing on disk beyond New Folder, which makes one folder in the folder on
screen: Open and Folder select it, and Save steps into it so the name being saved lands there.
The folder takes the first free name, New Folder, New Folder 2 and so on, as the browser's New
Folder does. A Save only answers with a path; the program that asked creates the file.

The footer carries a name-or-path field in every mode, as the desktop dialogs do. In `open` it
takes a name in the folder on screen or a path anywhere: Enter enters a folder and answers a
file, and a name the filter rejects stays unanswerable. In `save` it is the file to write, and
in `folder` it names the folder to answer with, falling back to the one on screen. Clicking a
row puts that row's name in the field, which typing then takes over from; a set of rows lists
the names the choice would return, separated by commas. The field completes the name or path
being typed: the folder's names, or the entries of any folder the path names, with folders
first, only folders in a `folder` dialog, only the filter's files in an `open`, and every file
in a `save`. Tab takes the name the keyboard is on, Up and Down choose another, and a folder's
completion ends in a separator and shows what is inside it. The panel shows the first eight
names that fit, a shortlist rather than the folder's whole list. A name that begins with a dot
completes once its dot is typed, whether or not hidden files are shown; otherwise the folder's
hidden names stay out until Show Hidden Files is on. Escape closes the completion panel
before it reaches the replace question. The dialog answers the browser's view shortcuts — Select
All, Deselect All, Invert Selection, Show Hidden Files, Back, Forward, Enclosing Folder, Refresh,
New Folder, List/Grid and the Inspector toggle — and none of the other commands
that would change a file: no rename or trash reaches the rows it shows. A letter typed over the
rows jumps to the name it starts, as the browser does. A Save over a file that is already there
asks first, and Escape closes that question before the dialog.

On Linux the picker can be the desktop's own file dialog. `sheath portal install` writes the
portal and D-Bus service files (both inert until asked for) and prints the line that opts in,
for the `portals.conf` the session reads — `$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf`
(`~/.config` when that is unset), or the one in `$XDG_DESKTOP_PORTAL_DIR` when the session sets
it: that variable replaces both folders, so a session using it scans only its own folder for
backends and reads only its own `portals.conf`, and install puts the portal file there and names
that file:

```ini
[preferred]
org.freedesktop.impl.portal.FileChooser=sheath
```

The key is the portal interface's own name, like the `Secret` and `Access` lines around it;
`FileChooser=sheath` looks reasonable but is not a key xdg-desktop-portal knows, so the
interface quietly falls back to the `default=` backends.

A backend in the data folder is read by xdg-desktop-portal 1.20.1 and later; one in
`XDG_DESKTOP_PORTAL_DIR` is the older arrangement those sessions already use. Restart
`xdg-desktop-portal` (or log out and back in) after installing: it reads both files at startup.

```sh
sheath portal uninstall   # removes both files again
```

While installed, applications that ask the portal for a file dialog get Sheath's picker:
Firefox on Wayland, or Chrome and other Electron apps with `GTK_USE_PORTAL=1`. GTK and Qt apps
that draw their own dialog are unaffected, as are macOS and Windows, which do not allow a
third-party file picker.

## Web build

Rune's web target draws the same views in a browser tab through one WebGPU canvas. A tab has no
filesystem, so the web build browses an in-memory demo folder: opening, renaming, copying,
moving, creating and deleting work inside the tab, and a reload starts over.

The KDL files are real: `config.kdl`, `keybinds.kdl`, `views.kdl`, `session.kdl` and
`places.kdl` live in the browser's origin-private file system (OPFS), so settings, shortcuts,
remembered folders and sidebar places survive a reload of the page. They stay in that browser's
profile for that origin, not in the config folder the desktop build uses.

The folder button in the path bar opens the browser's folder picker and shares a real folder
with the tab through the File System Access API, with read-write permission. The folder appears
in the sidebar under `/granted` and can be browsed, searched, previewed, renamed, copied,
moved, deleted and written to like the demo tree, and pictures preview there: the browser
decodes the file (EXIF orientation included) and Rune draws the RGBA. An open folder stays
shared for the tab's lifetime; grant it again after a reload. Aliases and the system Trash
need the desktop build.

Opening files with the system, the terminal, the system Trash and folder watching are native
only; pictures in the demo tree are fetched and decoded by the browser instead of by the app.

Requires the wasm target, Python 3.11+ and the wasm-bindgen CLI matching `Cargo.lock`:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked
scripts/web
python3 -m http.server 8000 -d target/web   # or: bun scripts/serve.js
```

Open <http://localhost:8000> in a browser with WebGPU. `scripts/web` finds the Rune checkout
Cargo fetched and runs its packager, writing a static bundle to `target/web`; serve the whole
folder, `snippets/` included. Serve the folder, never `index.html` on its own: the page imports
`app.js` and fetches `app_bg.wasm` as modules, so a server rooted elsewhere (or one that rewrites
missing paths to HTML) answers with `text/html` and the browser refuses it as a module.

Release builds are optimized with `wasm-opt -Oz`, which takes `app_bg.wasm` from about 14.8 MB
to 7.2 MB (4.1 MB to 3.0 MB gzipped). If Binaryen is not on `PATH`, the script uses `npx` or
`bunx` to fetch it; `--no-opt` skips the pass, and `--dev` never runs it. Rune's `embedded-fonts`
default is off: it bundles Inter and IBM Plex Mono as fallbacks, but the app registers the theme's
faces itself, so those 1.3 MB would never be used.

First paint does not wait for the app: the page draws its own shell as soon as the HTML parses
and starts the wasm download during parsing, and wasm-bindgen compiles the module while it
streams. The module cannot be split into lazy chunks — a Rust `cdylib` with wasm-bindgen is one
module, and about 1.9 MB of it is static data (the theme's fonts and glyph tables) that the first
frame needs anyway. The web build cannot borrow fonts from the OS either: Rune shapes and
rasterises text itself, its font lookup is empty on `wasm32`, and only the app's registered bytes
exist in a tab. Cutting transfer size is the lever that works, which is why `bun
scripts/serve.js` gzips the bundle instead of sending 8.6 MB.

With Bun, the repository's own static server does the same:

```sh
bun scripts/serve.js            # http://localhost:3000
PORT=8080 bun scripts/serve.js
```

`--dev` builds faster and about three times as large, and `--watch` rebuilds and reloads the
page on a save:

```sh
scripts/web --dev --watch
```

## Live editing

Rune's opt-in `hot` feature patches function bodies into the running window. The feature is
declared in `Cargo.toml`; normal `cargo run` builds still leave it off. `scripts/dev`
finds the Rune checkout Cargo already fetched for the pinned revision and runs its launcher
from there. It needs Python 3.13+ and Dioxus CLI 0.7.10 at `~/.cargo/bin/dx` (`RUNE_DX`
overrides the path):

```sh
cargo install dioxus-cli --version 0.7.10
scripts/dev --patch 'src/**/*.rs'
```

The first build is a full development build and takes a while. Compiler artifacts land in the
Rune checkout's `target/live-edit-build`, not Sheath's `target/`. Save a function-body edit in a
patched file and the existing window rebuilds its view; app state, selection, scroll offsets
and spring tracks stay put. A patched view that panics falls back to the startup view. Edits to
types, signatures, imports, constants, impl methods, startup code, dependencies or assets print
**Restart needed**; `scripts/dev` rebuilds and relaunches on its own, without migrating
state. `--patch` can repeat, so narrow it to the files you are editing.

This is a state-preserving loop, not a subsecond one: a save rebuilds the patched code and hands
it to the running window, so the wait is seconds rather than milliseconds. Physical iOS devices
are unsupported by this backend.

## Headless perf runs

A release build rejects Rune's headless flags unless built with dev tooling (`hot` and debug
builds have it too), so measure with `--features frame-profile`, which implies `tooling`; the
default build is unchanged. A script is a JSON array of timestamped events
(`scripts/perf-coast.json` is a small example):

```sh
cargo build --release --features frame-profile
RUNE_FRAME_LOG=target/frame.log ./target/release/sheath ~/some/fixtures \
  --script scripts/perf-coast.json --first-pixels \
  --frames 60 --fps 120 --size 1180x760 --scale 2
```

The run prints a frame-cpu summary and a `rune-frame-profile` line on stderr (the mean
excludes frame 0; p50/p95 include it, and the same line prints the first frame's own time);
`RUNE_FRAME_LOG` also writes one JSON line per frame to that file, so a run can be read as a
distribution rather than only the summary.

`--first-pixels` prints one `rune-first-pixels` line on stdout once the first frame's pixels
are readable. Its `headless_ms` runs from inside the headless run — after argument parsing
and the app's pre-launch work in `launch()` — to after the first frame's readback and decode,
so a wrapper timing the whole process reads higher: say which clock a number came from. The
fields are a breakdown with gaps between them, not a partition of `headless_ms`: `state_ms`
covers script load through building the app's initial state and window, `runtime_ms` is the
window-pool assembly interval, `gpu_init_ms` is the isolated GPU device and renderer
creation slice, and `frame_cpu_ms` is the first frame's wall time despite the name (the
separate `cpu_ms` in frame-log rows is thread CPU); `readback_ms` and `pixel_bytes` are
reported too. That line is the startup number; the frame-cpu summary is throughput over the
run's frames.

Two scripts measure startup itself. `scripts/perf-startup.json` marks `start`, taps the one
row of a fixture folder holding a single `hello.txt` file (`f:hello.txt`, waiting up to 10 s
for the row to mount) and marks `interactive`, then `end` at 0.25 s — exit 0 proves the row
mounted and the tap found it. `scripts/perf-avar.json` does the same for the standalone
terminal window: it taps the first pane's grid (`grid-1`), types `echo PERFSTARTUPOK` and
presses Enter; snapshot the tree at the end mark (`--tree out.json --tree-at mark:end`) to
verify the shell's answer was drawn. Build `avar` with its own flags,
`cargo build --release -p avar --features frame-profile`; those are off by default there too,
so the shipped `avar` is unchanged. With `--realtime` each mark also prints a `rune-mark`
line on stdout as it is reached; the number it carries is script time (`start` and
`interactive` are both `t` 0), so a harness must timestamp line arrivals, and the
`start`-to-`interactive` arrival delta excludes the init before frame 0 — the await
succeeding (and process wall time) is the evidence.

A run reaches `(frames - 1) / fps` seconds of script time, counting expanded events (a tap's
release lands 0.08 s after its press; typed characters every 0.035 s): cover the last
expanded event or later events never run — avar's Enter at 0.8 s and end at 1.0 s need at
least `--frames 121` at 120 fps. Discard the first run and report the median of the next
seven like-for-like runs: the first carries cold caches the rest do not, and one run's
first-pixels time is not yet a measurement.

## Rune diagnostics

[docs/rune-diagnostics.md](docs/rune-diagnostics.md) documents Rune's diagnostics here:

| Variable | Fires on | Builds |
| --- | --- | --- |
| `RUNE_PERF_WARN=0` | Silences debug stall/overbuild warnings | debug only |
| `RUNE_COMMIT_BUDGET_MS=N` | Commit over `N` ms: view/layout/text/apply split | any non-wasm |
| `RUNE_PERF=1` | Slow interaction traces to a loopback OTLP collector | any non-wasm; ambient needs `tooling` |
| `RUNE_FRAME_LOG=FILE` | Per-frame JSON lines | `frame-profile` |

Headless, only `RUNE_PERF=1` turns tracing on. Sheath's own 250 ms `sheath.log` is
separate: folder only, every desktop build.

## Terminal

The terminal is opt-in: build with `--features terminal` (which needs Zig; see "Run" above).
A default build has no terminal in it — the pane and its menu items still open, showing why
there is no shell instead of starting one — and everything else is the same file manager.

With the feature on, the bottom pane is a real terminal: a shell on a PTY in the folder on
screen, with Ghostty's VT core parsing what the program writes and Rune drawing the cells.
It keeps ~250,000 lines of scrollback, reflows on resize, and follows the theme's foreground,
background and cursor colours
while keeping Ghostty's ANSI palette. Desktop builds stream the grid as one texture;
`cargo run --features terminal,text-renderer` builds the earlier text-row renderer
instead, and the web build always uses it.

- **Collapsing, and closing.** The header's chevron (or the pane's own shortcut) collapses the
  pane; the shell keeps running and the same session comes back. The close button ends the
  shell, so opening the pane again starts a fresh one. A shell that exits closes the pane too,
  and `avar`, the standalone window, with it.
- **Resizing.** Drag the pane's top edge; the shell reflows as it moves. A drag stops at the
  minimum height; pushing a little further past it collapses the pane, and dragging the handle
  up from the bottom opens it again once the drag reaches the minimum. A click on the collapsed
  handle opens it at the height it had.
- **Scrolling.** The wheel and a trackpad scroll the history smoothly, a pixel at a time rather
  than a row. Anything you type jumps back to the live tail.
- **Selecting.** Drag over the grid to select, double-click a word, triple-click a line, or
  Alt+drag a block of columns; **Ctrl+Shift+A** (Cmd+Shift+A on macOS) selects it all.
  **Ctrl+Shift+C** (Cmd+Shift+C on macOS) copies the selection, and **Ctrl+Shift+V** pastes,
  wrapping in bracketed paste when the program asked for it.
- **Searching its history.** **Ctrl+Shift+F** (Cmd+Shift+F on macOS) opens a field over the grid:
  every match is marked, Return and Shift+Return walk them, and Escape closes it.
- **Links.** Cmd+click (Ctrl+click off macOS) opens the link under the pointer when a program
  printed one with OSC 8. `http`/`https`, `mailto` and `file` links go to the system's launcher;
  any other scheme is left alone rather than handed to an arbitrary handler.
- **Programs that want the mouse** get the clicks, drags and wheel instead of a selection, so
  `htop`, `vim` and `less` behave as they do in Ghostty. Hold Shift to take the mouse back and
  select text.
- **What a program can ask it for.** Titles (OSC 0/2), the shell's directory (OSC 7, which the
  header falls back to), notifications for the desktop (OSC 9 and 777, as toasts), its own
  progress (OSC 9;4, drawn in the pane's header), its own background and colours (OSC 10/11),
  links over its text (OSC 8), the clipboard (OSC 52), focus in and out (mode 1004), which
  light or dark side of the theme it is drawing on, the `xterm-ghostty` terminfo entry, and
  synchronized output (mode 2026), so a screen a TUI redraws never shows its half-written
  frame. Underlines keep their style and colour: single, doubled, curly, dotted or dashed.
- **Which keys reach the shell.** While the pane has focus it keeps everything, Ctrl-C included;
  only the command bar, Settings and the pane's own shortcut reach the app. Clicking the file list
  takes the keyboard back.

Its height is remembered in `session.kdl`. The web build, and a desktop build made without
`--features terminal`, have no shell and say so in the pane.

## Controls

| Action | Control |
| --- | --- |
| Select rows | Click; Shift+click or Shift+arrow for a range; Cmd/Ctrl+click to toggle |
| Select all, none or the rest | Cmd/Ctrl+A, Shift+Cmd/Ctrl+A, or the command bar |
| Select with a box | Drag in the empty space below the rows; Shift adds, Cmd/Ctrl toggles |
| Open a folder or file | Double-click, or Return |
| Jump to a name | Type its first letters; repeat a letter to cycle matches |
| Back / forward | Cmd/Ctrl+[ and Cmd/Ctrl+] |
| Go to a folder by path | Cmd/Ctrl+L |
| Search this folder and below | The search field, or / to focus it; Escape clears it |
| Sort or resize | Click a column header, or a sort button above the tiles; drag a header edge |
| Keep or drop a column, or sort folders first | Right-click a column header or the grid's sort toolbar |
| List or grid | The layout button in the toolbar, or the command bar |
| Inspector on or off | The inspector button in the toolbar, or the command bar |
| Rename / move / trash | F2, Shift+Cmd/Ctrl+M, Cmd/Ctrl+Backspace |
| Delete for good | Shift+Delete (Shift+Cmd+Backspace on macOS) |
| New folder | Shift+Cmd/Ctrl+N, the toolbar button, an empty folder's button, or a chosen folder's row menu |
| New file | Cmd/Ctrl+Alt+N |
| Copy, cut, paste, duplicate | Cmd/Ctrl+C, X, V, D; copy and cut also reach the system clipboard, and paste reads it |
| Make an alias | The row menu, or the command bar: `Make Alias` |
| Extract from an archive | The row menu inside an archive, or the command bar: `Extract…` |
| Copy path | Shift+Cmd/Ctrl+C, or the row menu; paths under your home folder start with `~` |
| Copy name | The row menu, or the command bar: `Copy Name` |
| Command bar | Cmd/Ctrl+P |
| Show or hide the terminal | Ctrl+Shift+T (Cmd+Shift+T on macOS), the row menu, or the command bar: `Open Terminal Here` |
| Copy the terminal selection | Ctrl+Shift+C (Cmd+Shift+C on macOS) |
| Paste into the terminal | Ctrl+Shift+V (Cmd+Shift+V on macOS) |
| Open a link in the terminal | Cmd/Ctrl+click |
| Reveal in the system file manager | The row menu, or the command bar: `Reveal in File Manager` |
| Reorder places | Drag a place in the sidebar |
| Add to the sidebar | Drag a folder or file from the list between sidebar places, or the row/folder menu's `Add This Folder to the Sidebar` |
| Place menu | Right-click a place in the sidebar |
| Mount or unmount a drive | Click a drive in the sidebar; the button at the left of a mounted row unmounts it |
| Move or copy by dragging | Drag a row onto a folder, place, drive or path-bar crumb: same volume moves, another copies; hold Option (Ctrl off macOS) mid-drag to copy, Cmd (Shift off macOS) to move; dropping on the terminal instead types their paths there |
| Drag out to another app | Drag a row's picture (or a tile's) out of the window; the name keeps the internal drag |
| Drop files in from another app | Drop on a folder row or tile, a place, a drive, a crumb, the empty space, or the terminal pane (which types their paths, and any dropped text) |
| The folder's own menu | Right-click the empty space below the rows |
| Settings | Cmd/Ctrl+, |
| Rules | The command bar: `Show All Rules`, `Save This Layout as a Rule`, `View Rules for This Folder` / `Entry` |

Renaming several chosen rows at once names them in the order they read: the name you type, then a
number, then the extension each one keeps. Double-clicking a file opens it with the system opener
(`open`, `xdg-open` or `start`). Paste
lands in the folder on screen, or inside it when exactly one folder is selected, and keeps the
item's name unless that name is taken where it lands. The settings
panel can change any shortcut.

## Configuration

The settings, rules, keybinds and remembered places are KDL files;
[docs/configuration.md](docs/configuration.md) names the folder on each platform and the
shape of every file.

## Not there yet

No per-entry icons or badges. The terminal draws text, colours, underline styles and search
matches, but not Kitty graphics or images, and has no IME pre-editing.
