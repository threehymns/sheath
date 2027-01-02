//! Watching the icon theme's inputs: the desktop's theme choice, the roots where theme folders
//! appear, and the active chain's folders where icons are edited.
//!
//! One watcher covers all of them. Events coalesce into a quiet spell so a package upgrade
//! writing many icons rebuilds the theme once, not once per file. Access events are ignored:
//! reading an icon or `index.theme` is not a change, or the app's own lookups would wake it
//! forever.

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rune::Waker;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long the inputs must stay quiet before the theme is rebuilt.
const QUIET: Duration = Duration::from_millis(150);
/// The longest a stream of changes waits before one rebuild, so a theme being unpacked still
/// shows its new icons about once a second.
const CAP: Duration = Duration::from_secs(1);

/// What a watcher event means to the poll.
#[derive(Default)]
pub(super) struct WatchPoll {
    pub changed: bool,
    pub due: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Watch {
    watcher: Option<RecommendedWatcher>,
    pending: Option<Arc<AtomicBool>>,
    first: Option<Instant>,
    due: Option<Instant>,
}

impl Watch {
    /// Opens a watcher over `targets`, waking `wake` once per quiet spell. The old watcher
    /// stays open until the new one is registered, and both share one pending flag, so a
    /// change during discovery or registration is not lost. A watcher the platform refuses
    /// leaves the old one in place.
    pub(super) fn arm(&mut self, wake: Waker, targets: Targets) {
        let dirs = targets.dirs();
        let pending = self
            .pending
            .clone()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let flag = pending.clone();
        let notify_wake = wake.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else {
                return;
            };
            if !targets.relevant(&event) {
                return;
            }
            if !flag.swap(true, Ordering::SeqCst) {
                notify_wake();
            }
        });
        let Ok(mut watcher) = watcher else {
            return;
        };
        for (dir, mode) in dirs {
            let _ = watcher.watch(&dir, mode);
        }
        self.watcher = Some(watcher);
        self.pending = Some(pending.clone());
        self.first = None;
        self.due = None;
        if pending.load(Ordering::SeqCst) {
            wake();
        }
    }

    pub(super) fn disarm(&mut self) {
        self.watcher = None;
        self.pending = None;
        self.first = None;
        self.due = None;
    }

    pub(super) fn poll(&mut self, now: Instant) -> WatchPoll {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.swap(false, Ordering::SeqCst))
        {
            let first = *self.first.get_or_insert(now);
            self.due = Some((now + QUIET).min(first + CAP));
        }
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            self.first = None;
            return WatchPoll {
                changed: true,
                due: None,
            };
        }
        WatchPoll {
            changed: false,
            due: self.due,
        }
    }
}

/// The directories the active resolution reads, and which of their events can change it.
pub(super) struct Targets {
    config_home: Option<PathBuf>,
    config_dirs: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    theme_dirs: Vec<PathBuf>,
}

impl Targets {
    pub(super) fn new(inputs: &super::Inputs, theme_dirs: Vec<PathBuf>) -> Targets {
        let config_dirs = inputs
            .config_home
            .iter()
            .flat_map(|home| ["gtk-4.0", "gtk-3.0"].map(|dir| home.join(dir)))
            .collect();
        Targets {
            config_home: inputs.config_home.clone(),
            config_dirs,
            roots: inputs.roots.clone(),
            theme_dirs,
        }
    }

    fn dirs(&self) -> Vec<(PathBuf, RecursiveMode)> {
        let mut dirs: Vec<(PathBuf, RecursiveMode)> = Vec::new();
        let mut add = |path: &Path, mode| {
            if path.is_dir() && !dirs.iter().any(|(seen, _)| seen == path) {
                dirs.push((path.to_path_buf(), mode));
            }
        };
        if let Some(home) = &self.config_home {
            add(home, RecursiveMode::NonRecursive);
        }
        for dir in &self.config_dirs {
            add(dir, RecursiveMode::NonRecursive);
        }
        for root in &self.roots {
            add(root, RecursiveMode::NonRecursive);
        }
        for dir in &self.theme_dirs {
            add(dir, RecursiveMode::Recursive);
        }
        dirs
    }

    fn relevant(&self, event: &Event) -> bool {
        if matches!(event.kind, EventKind::Access(_)) {
            return false;
        }
        event.paths.iter().any(|path| self.reaches(path))
    }

    fn reaches(&self, path: &Path) -> bool {
        if let Some(home) = &self.config_home
            && (path == home
                || (path.parent() == Some(home)
                    && path.file_name().is_some_and(|name| {
                        name == "kdeglobals" || name == "gtk-4.0" || name == "gtk-3.0"
                    })))
        {
            return true;
        }
        if self.config_dirs.iter().any(|dir| {
            path == dir
                || (path.parent() == Some(dir)
                    && path.file_name().is_some_and(|name| name == "settings.ini"))
        }) {
            return true;
        }
        if self
            .roots
            .iter()
            .any(|root| path == root || path.parent() == Some(root))
        {
            return true;
        }
        self.theme_dirs
            .iter()
            .any(|dir| path == dir || path.starts_with(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch_with_pending() -> (Watch, Arc<AtomicBool>) {
        let pending = Arc::new(AtomicBool::new(false));
        (
            Watch {
                watcher: None,
                pending: Some(pending.clone()),
                first: None,
                due: None,
            },
            pending,
        )
    }

    #[test]
    fn a_change_waits_for_a_quiet_spell_and_a_later_change_restarts_it() {
        let (mut watch, pending) = watch_with_pending();
        let start = Instant::now();
        pending.store(true, Ordering::SeqCst);
        let first = watch.poll(start);
        assert!(!first.changed);
        assert_eq!(first.due, Some(start + QUIET));

        pending.store(true, Ordering::SeqCst);
        let later = start + Duration::from_millis(100);
        let second = watch.poll(later);
        assert!(!second.changed);
        assert_eq!(second.due, Some(later + QUIET));

        let due = second.due.unwrap();
        let fired = watch.poll(due + Duration::from_millis(1));
        assert!(fired.changed);
        assert!(fired.due.is_none());
    }

    #[test]
    fn a_stream_of_changes_rebuilds_once_a_second_at_most() {
        let (mut watch, pending) = watch_with_pending();
        let start = Instant::now();
        let mut due = None;
        for step in 0..12 {
            pending.store(true, Ordering::SeqCst);
            let poll = watch.poll(start + Duration::from_millis(step * 100));
            if poll.changed {
                due = Some(start + Duration::from_millis(step * 100));
                break;
            }
            due = poll.due;
        }
        assert_eq!(
            due,
            Some(start + CAP),
            "the stream is capped instead of postponing forever"
        );
    }

    #[test]
    fn arming_carries_a_change_the_replaced_watcher_saw() {
        let (mut watch, pending) = watch_with_pending();
        pending.store(true, Ordering::SeqCst);
        let woke = Arc::new(AtomicBool::new(false));
        let flag = woke.clone();
        let wake: Waker = Arc::new(move || flag.store(true, Ordering::SeqCst));
        let dir = tempfile::tempdir().unwrap();
        let targets = Targets {
            config_home: None,
            config_dirs: vec![],
            roots: vec![],
            theme_dirs: vec![dir.path().to_path_buf()],
        };
        watch.arm(wake, targets);
        assert!(
            woke.load(Ordering::SeqCst),
            "the replacement wakes for the carried change"
        );
        let start = Instant::now();
        let poll = watch.poll(start);
        assert!(!poll.changed);
        assert_eq!(poll.due, Some(start + QUIET));
        let fired = watch.poll(start + QUIET + Duration::from_millis(1));
        assert!(fired.changed);
    }

    #[test]
    fn only_paths_that_feed_resolution_are_relevant() {
        let targets = Targets {
            config_home: Some(PathBuf::from("/c")),
            config_dirs: vec![PathBuf::from("/c/gtk-4.0")],
            roots: vec![PathBuf::from("/icons")],
            theme_dirs: vec![PathBuf::from("/icons/Test")],
        };
        assert!(targets.reaches(Path::new("/c/kdeglobals")));
        assert!(targets.reaches(Path::new("/c/gtk-4.0")));
        assert!(targets.reaches(Path::new("/c/gtk-4.0/settings.ini")));
        assert!(targets.reaches(Path::new("/icons/Other")));
        assert!(targets.reaches(Path::new("/icons/Test/scalable/apps/folder.svg")));
        assert!(!targets.reaches(Path::new("/c/other-app/prefs.ini")));
        assert!(!targets.reaches(Path::new("/icons/Other/folder.svg")));
    }
}
