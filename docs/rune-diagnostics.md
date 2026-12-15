# Rune diagnostics

Rune carries its own development diagnostics beside the frame-profile summary in
["Headless perf runs"](../README.md#headless-perf-runs). Sheath pins Rune at `235bd0b`
(`Cargo.toml`) and already wires Rune's `tooling` and `frame-profile` features for release
builds (`--features tooling`, `--features frame-profile`); debug builds always have tooling.
This page names each signal, when it fires, and what it means in Sheath. All of it is off
unless noted: nothing here changes a shipped build's behaviour.

## The switches

| Variable | What fires | Builds | To turn it off |
| --- | --- | --- | --- |
| `RUNE_PERF_WARN=0` | Silences Rune's debug warnings (below), each printed once per site on stderr with a `(debug builds only; RUNE_PERF_WARN=0 silences)` suffix | Debug only — release builds contain none of it | Set it to `0`; any other value, or unset, leaves warnings on |
| `RUNE_COMMIT_BUDGET_MS=N` | One stderr line when a commit exceeds `N` ms: `rune: commit took … ms, over RUNE_COMMIT_BUDGET_MS=…: view …, layout … (text …), apply … ms`, the largest phase, what committed, and how many over-budget commits were left out. At most one line a second | Any build (not wasm32), no feature needed; watches a release build | Unset it (or set a non-positive/unparseable value). `RUNE_PERF_WARN=0` does not silence it |
| `RUNE_PERF=1` | Interaction tracing: an interaction slower than the threshold (default 1000/60 ms) is sent at once as a named `ui.interaction` trace — route, control and action, the phase split (`queue_wait`, `update` broken into view/commit/layout/text/paint/apply, `encode`, `present_wait`), commit reasons and rebuilt subtrees — to a local OTLP/HTTP collector (JSON). Slow frames no input caused go as `ui.frame`; per-signature histograms roll up every minute | Any build with `RUNE_PERF=1`. Without it, a loopback `OTEL_EXPORTER_OTLP_ENDPOINT` also turns tracing on, but only in debug builds and release builds with `tooling` (`--features tooling` here) | `RUNE_PERF=0` turns it off over either trigger; wasm32 sends nothing |
| `RUNE_PERF_SLOW_MS=N` | Changes the interaction threshold above from 1000/60 ms; a small `N` (say `1`) makes ordinary scripted input produce traces you can capture | Same gate as `RUNE_PERF` | Unset it for the frame-rate default |
| `RUNE_FRAME_LOG=FILE` | One JSON line per frame. In a live window the stages are nanosecond timings (input, acquire, build phases, upload, encode, submit, present, CPU); a headless run instead writes per-phase millisecond fields (`view_ms`, `commit_inclusive_ms`, `layout_inclusive_ms`, `shape_ms`, `paint_ms`, `apply_ms`, `update_ms`, `encode_submit_ms`, `cpu_ms`, plus per-phase CPU) and a closing summary line with the process memory footprint | Requires the `frame-profile` feature in any build (`--features frame-profile`); ordinary builds compile none of it | Unset it |

Two gate details matter headlessly. A headless run turns interaction tracing on only for an
explicit `RUNE_PERF=1` — an ambient loopback `OTEL_EXPORTER_OTLP_ENDPOINT` is ignored there,
so agents' snapshots and tests do not send. And a release build without `tooling` likewise
ignores an ambient endpoint unless `RUNE_PERF=1` is set. With `RUNE_PERF=1` and no loopback
endpoint, traces go to Rune's default local collector address, `127.0.0.1:27686`.

## What the warnings mean in Sheath

Rune's `perf_warn` family (debug builds only, once per site, `RUNE_PERF_WARN=0` silences)
includes slow-first-frame, idle-draw, poll and memo warnings beside the two that bite here:

- **A callback blocked on the main thread.** A handler, press/key callback or `poll` whose
  blocked wall time passes 8 ms warns as `` `<name>` blocked N ms (CPU M ms) on the main
  thread ``, naming the handler's site (its name and element path, digits stripped, so the
  rows of one list share a site). Blocked is not the same as busy: time spent computing
  counts as CPU and stays quiet, so this warning means the callback waited — on disk, a
  lock, a synchronous spawn — rather than worked. In Sheath that is a row handler doing
  folder I/O inline, or the poll hook (drive refresh, folder watching, thumbnail landing)
  holding the frame up. The advice in the message is the fix: move the IO off the main
  thread (Rune's `Latest`, or a thread, which is how the listing and search already run).
- **A virtual list built far more rows than it mounts.** A `virtualize` list that built
  over 200 rows and over four times what it mounts warns once per list, naming the
  `.virtualize` site. Sheath's file views — the table (`src/ui/table.rs`), the tile grid
  (`src/ui/grid.rs`) and the command palette (`crates/actions-ui`) — already use
  `.virtual_rows(...)`, which builds only the mounted rows (plus overscan), so this warning
  here means a regression: something is building a view child for every entry in the folder
  again, and open/scroll cost will grow with folder size. Treat it as a stop sign, not noise.

The commit budget is the same idea at frame granularity, in any build: set
`RUNE_COMMIT_BUDGET_MS=1` over a scripted session and every commit over 1 ms says where its
time went (view, layout with its text share, apply) and what made the frame commit — a
scroll, a poll landing thumbnails, a key handler. It is the fastest way to tell "the view
rebuilds too much" from "layout of a huge folder is slow" in a release build, with no code
change and no feature flag.

## Sheath's own stall log is the other half

`src/stall.rs` writes a line to `sheath.log` in the config folder (and to stderr) when a
whole frame — poll hook through handlers to the built view, timed in `src/app.rs`'s
`frame_begins`/`frame_built` — takes 250 ms or more, naming only the folder on screen; a
watchdog adds a line while a frame is still stuck past 20 s. It runs in every desktop build,
release included, and the wasm build has no log file and no frame clock, so it stays out.

The split of labour:

- **`sheath.log` (250 ms, folder only, every desktop build):** the user-visible freeze a person can
  hand over after the fact — which folder was on screen, how long nothing finished. It
  cannot say which handler blocked.
- **Rune's debug warnings (8 ms blocked, handler site, debug only):** which callback waited
  and why, during development. Gone in release, by design.
- **The commit budget (any non-wasm build, you set the threshold):** the per-commit phase split
  that connects the two — reproduce the freeze under `RUNE_COMMIT_BUDGET_MS`, read whether
  view, layout, text or apply ate the frame.

## Capturing an interaction trace

Run any local OTLP/HTTP collector (or a stub that records POST bodies) on the default
`127.0.0.1:27686`, or point `OTEL_EXPORTER_OTLP_ENDPOINT` at a loopback collector, then:

```sh
RUNE_PERF=1 RUNE_PERF_SLOW_MS=1 ./target/release/sheath ~/some/fixtures \
  --script scripts/perf-coast.json --frames 60 --fps 120 --size 1180x760 --scale 2
```

(`--features frame-profile` build, as in "Headless perf runs"; a debug build needs no
feature.) Each slow interaction arrives as one `ui.interaction` span gathering its phase
spans; `RUNE_PERF_SLOW_MS=1` lowers the 16.7 ms threshold so a scripted wheel or keypress
qualifies without needing a genuinely slow machine. In a live window, an ambient loopback
`OTEL_EXPORTER_OTLP_ENDPOINT` is enough in debug or `tooling` builds — no `RUNE_PERF` needed.

## What is not tested here, deliberately

Rune's captured warning log is `pub(crate)` under `cfg(test)`, so a Sheath test cannot
assert that a Rune warning fired; and a wall-clock test that makes a real handler block for
8 ms would be flaky under CI load. Sheath's asserting pattern stays the synthetic one in
`src/stall.rs`'s tests (back-date the frame mark past `LONG`, read the log line back), which
needs no sleeping thread and no clock luck. Every switch and field named on this page was
verified against the pinned Rune sources (`tooling/perf_warn.rs`,
`tooling/perf_warn/budget.rs`, `tooling/interaction/`, `frame/profile.rs` at `235bd0b`);
live captures — a `RUNE_COMMIT_BUDGET_MS=1` stderr line and `ui.interaction` spans against
a stub collector — still want one manual headless pass on a calm machine, and belong in
the commit that adds them rather than in CI. Expect no debug warnings from that pass over
a local folder: the file views already build only mounted rows, and a stall warning needs
a callback that genuinely blocks, which scripted input does not produce.
