//! A log line for frames that took far longer than a frame should.
//!
//! A freeze leaves nothing behind: the window stops painting, and when it comes back there is no
//! trace of where it went. The poll hook marks the moment a frame begins, the view marks the
//! moment it has built, and a frame that took longer than [`LONG`] writes a line to the app's
//! log. Everything a frame does on the main thread runs between those two marks — the poll hook,
//! the queued input, the press and key handlers and the view — so a handler that waited on a
//! sleeping disk is timed, not just the list read.
//!
//! A frame that never comes back would only be logged after it did, which is no use if the window
//! has to be killed. A watchdog thread reads the same mark and writes the line while the frame is
//! still stuck, naming what the window was showing. A hidden window polls without painting, but
//! its drive refresh keeps resetting the mark every few seconds, so only a stuck UI thread leaves
//! it old enough to report.
//!
//! Writing a finished frame's line is the watchdog's work too, not the frame's: the frame hands
//! the line over and paints at once, so recording the stall does not deepen it. The watchdog is
//! spawned on the second frame rather than the first, which is still painting the window.

#[cfg(not(target_arch = "wasm32"))]
use chrono::{DateTime, Local, Utc};
#[cfg(not(target_arch = "wasm32"))]
use std::cell::Cell;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// A frame's own work this long or longer is written down. A 60 Hz frame takes 16 ms: this is
/// high enough that sorting a big folder does not fill the log, and low enough that anything a
/// person would call a freeze is caught.
#[cfg(not(target_arch = "wasm32"))]
pub const LONG: Duration = Duration::from_millis(250);

/// A frame still running this long after it began is written down while it is stuck.
///
/// A window that is hidden or covered keeps polling without painting, and its own drive refresh
/// wakes it every five seconds, so a frame mark left open by one of those polls is replaced long
/// before this. A mark this old means no poll came back either: the UI thread is stuck.
#[cfg(not(target_arch = "wasm32"))]
const STILL: Duration = Duration::from_secs(20);

/// The log, in the config folder beside the KDL files, so a person who sees a freeze can hand
/// it over without having started the app from a terminal.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
const LOG: &str = "sheath.log";

/// The config folder the log lives in, resolved once for the process: it does not move while
/// the app runs, and resolving it reads the environment each time.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
static LOG_DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();

#[derive(Default)]
pub struct Stalls {
    /// When the frame that is building began, marked by the poll hook and cleared by the view.
    #[cfg(not(target_arch = "wasm32"))]
    started: Cell<Option<Instant>>,
    /// The frame in progress, read by the watchdog that reports one that never ends.
    #[cfg(not(target_arch = "wasm32"))]
    beat: std::sync::OnceLock<Arc<Mutex<Beat>>>,
}

/// What the watchdog needs to name a stuck frame, and when it last said so.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Beat {
    at: Option<Instant>,
    folder: String,
    told: Option<Instant>,
    /// Lines finished frames handed off, drained and written by the watchdog so no frame
    /// pays for the log's disk work before it paints.
    #[cfg(not(test))]
    lines: Vec<String>,
    /// Frames marked so far; the watchdog spawns on the second (see `begin`).
    #[cfg(not(test))]
    begun: u32,
    /// Whether the one watchdog spawn has been claimed.
    #[cfg(not(test))]
    watching: bool,
}

impl Stalls {
    /// Marks the start of a frame. The poll hook runs before the frame's input, its handlers and
    /// its view, so everything one frame does on the main thread is timed from here.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn begin(&self, folder: &Path) {
        let at = Instant::now();
        self.started.set(Some(at));
        // A test drives `overdue` itself; a window needs a thread to notice a hang while its
        // only other thread is stuck.
        let shared = self
            .beat
            .get_or_init(|| Arc::new(Mutex::new(Beat::default())));
        let mut beat = lock(shared);
        beat.at = Some(at);
        beat.told = None;
        // The line reuses the string, so marking a frame does not allocate one per frame.
        beat.folder.clear();
        use std::fmt::Write as _;
        let _ = write!(beat.folder, "{}", folder.display());
        #[cfg(not(test))]
        {
            beat.begun = beat.begun.saturating_add(1);
            // Spawned on the second frame, not the first: the first frame is still painting
            // the window, and a thread spawn there is part of the stall this log exists to
            // catch. A finished first frame's handed-off line is written at the watchdog's
            // first tick, and the frames after it are covered while they run.
            if beat.begun > 1 && claim_watch(&mut *beat) {
                let watched = shared.clone();
                let spawned = std::thread::Builder::new()
                    .name("sheath-stall".to_owned())
                    .spawn(move || watch(watched));
                if spawned.is_err() {
                    // No watchdog claimed the lines: unclaim, so the next frame retries
                    // the spawn, and write what is queued now rather than lose it.
                    beat.watching = false;
                    let queued = std::mem::take(&mut beat.lines);
                    drop(beat);
                    for line in &queued {
                        write(line);
                    }
                }
            }
        }
    }

    /// A browser tab has no log file to append to, and no frame clock the standard library can
    /// read: the stall log belongs to the desktop window.
    #[cfg(target_arch = "wasm32")]
    pub fn begin(&self, _folder: &Path) {}

    /// Reports the frame that just built, if it took too long.
    ///
    /// The poll hook closes a frame whose poll drew nothing, since no view will run for it; the
    /// message says how long the frame took rather than claiming the work itself blocked.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn end(&self, folder: &Path) {
        let Some(started) = self.started.take() else {
            return;
        };
        if let Some(beat) = self.beat.get() {
            lock(beat).at = None;
        }
        let spent = started.elapsed();
        if spent < LONG {
            return;
        }
        self.hand_off(format!(
            "{} no frame finished for {:.1} s while showing {}",
            stamp(crate::clock::now()),
            spent.as_secs_f64(),
            folder.display()
        ));
    }

    /// Hands a finished frame's line to the watchdog, which writes it from there: the frame
    /// that just built is about to paint, and it must not pay for the log's disk work first.
    /// A test keeps the lines in this thread instead (see `write`).
    #[cfg(not(target_arch = "wasm32"))]
    fn hand_off(&self, line: String) {
        #[cfg(test)]
        write(&line);
        #[cfg(not(test))]
        {
            if let Some(beat) = self.beat.get() {
                lock(beat).lines.push(line);
            } else {
                // A frame began, and so made the beat, before it can end; this only keeps a
                // line from being lost if that pairing ever changes.
                write(&line);
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn end(&self, _folder: &Path) {}
}

#[cfg(not(target_arch = "wasm32"))]
fn lock(beat: &Arc<Mutex<Beat>>) -> std::sync::MutexGuard<'_, Beat> {
    // The main thread never panics while holding this, but a lock taken after a panic should
    // still let the log be written.
    beat.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Claims `beat`'s one watchdog spawn. The caller decides when the spawn is due (the second
/// frame, in `begin`); this only makes sure it happens once.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn claim_watch(beat: &mut Beat) -> bool {
    let claimed = !beat.watching;
    beat.watching = true;
    claimed
}

/// Watches the frame in progress and writes it down when it outlasts [`STILL`], and writes
/// the lines finished frames handed off. It is the only thread that appends to the log in
/// production, so no frame pays for the disk work and lines never interleave.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn watch(beat: Arc<Mutex<Beat>>) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let (queued, line) = {
            let mut beat = lock(&beat);
            let queued = std::mem::take(&mut beat.lines);
            let line = overdue(&mut beat);
            (queued, line)
        };
        for queued in queued {
            write(&queued);
        }
        if let Some(line) = line {
            write(&line);
        }
    }
}

/// The line for a frame that is still stuck, when it is time to say so again.
#[cfg(not(target_arch = "wasm32"))]
fn overdue(beat: &mut Beat) -> Option<String> {
    let at = beat.at?;
    let now = Instant::now();
    let spent = now.saturating_duration_since(at);
    // A frame that has been stuck for minutes fills the log slowly, not once every tick.
    if spent < STILL
        || beat
            .told
            .is_some_and(|told| now.saturating_duration_since(told) < STILL)
    {
        return None;
    }
    beat.told = Some(now);
    Some(format!(
        "{} a frame has not finished for {:.0} s while showing {}",
        stamp(crate::clock::now()),
        spent.as_secs_f64(),
        beat.folder
    ))
}

/// The config folder the log lives in, resolved once (see `LOG_DIR`).
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn log_dir() -> Option<&'static std::path::PathBuf> {
    LOG_DIR.get_or_init(crate::config::dir).as_ref()
}

/// Appends one line to the log. In production this runs only on the watchdog thread, so a
/// frame never pays for the disk work. A test keeps the lines in this thread so it can read
/// them back without touching the config folder.
#[cfg(not(target_arch = "wasm32"))]
fn write(line: &str) {
    #[cfg(test)]
    LOG_LINES.with_borrow_mut(|lines| lines.push(line.to_owned()));
    #[cfg(not(test))]
    {
        // Debug builds already print Rune's own callback warnings here; a stall belongs with
        // them, and a release build started from a terminal gets the same line.
        eprintln!("sheath: {line}");
        if let Some(dir) = log_dir() {
            use std::io::Write;
            // Made again before each append: setup's `Store::watch` made it once,
            // before the first frame, and the folder can go away while the app runs.
            // This writes only stall lines, on the watchdog (or the spawn-failure
            // fallback), so the mkdir never delays a frame.
            let _ = std::fs::create_dir_all(dir);
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(LOG))
            {
                let _ = writeln!(file, "{line}");
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    static LOG_LINES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn take_log() -> Vec<String> {
    LOG_LINES.take()
}

/// The moment a stall is written down, in UTC: `2026-11-20 01:09:03Z`.
#[cfg(not(target_arch = "wasm32"))]
fn stamp(at: DateTime<Local>) -> String {
    at.with_timezone(&Utc)
        .format("%Y-%m-%d %H:%M:%SZ")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_stamp_names_the_day_and_the_clock_in_utc() {
        let at = Utc
            .timestamp_opt(1_700_000_000, 0)
            .single()
            .expect("a real moment")
            .with_timezone(&Local);
        assert_eq!(stamp(at), "2023-11-14 22:13:20Z");
    }

    #[test]
    fn a_slow_frame_is_written_down() {
        let _ = take_log();
        let stalls = Stalls::default();
        stalls.started.set(Some(Instant::now() - LONG));
        stalls.end(Path::new("/Volumes/Backup/Photos"));
        let lines = take_log();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("no frame finished for"), "{lines:?}");
        assert!(lines[0].contains("/Volumes/Backup/Photos"), "{lines:?}");
    }

    #[test]
    fn a_frame_that_kept_up_writes_nothing() {
        let _ = take_log();
        let stalls = Stalls::default();
        stalls.begin(Path::new("/home/reader"));
        stalls.end(Path::new("/home/reader"));
        assert!(take_log().is_empty(), "a frame inside the budget is quiet");
        // The view already took the mark, so a second report has nothing to say.
        stalls.end(Path::new("/home/reader"));
        assert!(take_log().is_empty(), "one frame is reported once");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_frame_still_stuck_is_written_down_before_it_ends() {
        let mut beat = Beat {
            at: Some(Instant::now() - STILL),
            folder: "/Volumes/Backup".to_owned(),
            told: None,
        };
        let line = overdue(&mut beat).expect("a frame stuck this long is reported");
        assert!(line.contains("a frame has not finished for"), "{line}");
        assert!(line.contains("/Volumes/Backup"), "{line}");
        // The next line waits another interval, so a minute-long hang is not sixty lines.
        assert!(overdue(&mut beat).is_none(), "the same hang is said once");
        beat.at = None;
        assert!(
            overdue(&mut beat).is_none(),
            "a frame that finished is not reported again"
        );
    }
}
