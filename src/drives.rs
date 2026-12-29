//! External devices, and the sidebar's "Devices" section.
//!
//! A mounted device opens like any other place. Its row carries an unmount button on the left.
//! A device that is plugged in but not mounted is listed too: pressing it mounts it, then opens
//! its folder. The platform modules do the probing and the mounting; this module owns the list
//! the sidebar reads and the rules the buttons follow.
//!
//! Besides storage volumes (flash drives, external disks, SD cards), the list covers optical
//! discs and, where the platform can mount them, phones (MTP/iPhone), cameras (PTP) and media
//! players. The row's icon says which kind it is.
//!
//! Both probing and mounting run on worker threads: `diskutil` can take a while on a sleeping
//! drive, and a macOS refresh makes several calls, so the window must keep painting its spinner
//! meanwhile.
//!
//! The web build has no drives: a browser tab cannot mount one.

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(all(unix, not(target_os = "macos")))]
use linux as platform;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
use web as platform;

use rune::{Latest, Waker};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How often a running window looks for a drive that was plugged in or pulled out.
///
/// Trade-off: every window re-runs a platform subprocess (`lsblk`, `diskutil`, PowerShell)
/// per probe and stays awake between probes, so the old 5s cadence forked that tool forever,
/// per window, even on a machine where the tool is broken. At 15s a drive plugged in later
/// appears up to 15s late, and a drive pulled out from under its mountpoint is noticed up to
/// 15s after the pull (the probe diff is the reliable gone signal; the watcher alone misses
/// the empty folder a Linux mount leaves behind). That latency is the price of not forking a
/// subprocess every few seconds in every window for the life of the app.
const REFRESH_EVERY: Duration = Duration::from_secs(15);

/// Ceiling for the probe-error backoff in [`backoff_interval`].
const MAX_REFRESH_EVERY: Duration = Duration::from_secs(60);

/// How long to wait after a probe that just landed: the plain cadence after a success,
/// doubling per consecutive failure up to [`MAX_REFRESH_EVERY`]. A broken probe tool is then
/// re-forked at most once a minute per window instead of every cadence forever, while a
/// healthy machine keeps the plain cadence. A success resets the count (see `poll`).
fn backoff_interval(failures: u32) -> Duration {
    if failures == 0 {
        return REFRESH_EVERY;
    }
    let scale = 2u32.checked_pow(failures).unwrap_or(u32::MAX);
    REFRESH_EVERY.saturating_mul(scale).min(MAX_REFRESH_EVERY)
}

/// The work a drive row can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveAction {
    Mount,
    Unmount,
}

impl DriveAction {
    /// The word the sidebar shows while the worker runs.
    pub fn verb(self) -> &'static str {
        match self {
            DriveAction::Mount => "Mounting",
            DriveAction::Unmount => "Unmounting",
        }
    }

    fn command(self) -> &'static str {
        match self {
            DriveAction::Mount => "mount",
            DriveAction::Unmount => "unmount",
        }
    }
}

/// What kind of external device a row is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveKind {
    /// A block-storage volume: a flash drive, external disk, memory card or card reader.
    #[default]
    Storage,
    /// An optical disc: CD, DVD or Blu-ray.
    Optical,
    /// A phone, tablet, media player or e-reader that exposes MTP or an iPhone's AFC.
    Phone,
    /// A camera that exposes its photos over PTP or MTP.
    Camera,
}

/// One external device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// Stable across a remount where the platform has a filesystem UUID for it.
    pub id: String,
    pub name: String,
    /// What the platform's mount and unmount commands take.
    pub device: String,
    /// Where it is mounted, or `None` while it is not.
    pub mountpoint: Option<PathBuf>,
    pub kind: DriveKind,
}

impl Drive {
    pub fn is_mounted(&self) -> bool {
        self.mountpoint.is_some()
    }

    pub fn path(&self) -> Option<&Path> {
        self.mountpoint.as_deref()
    }

    /// The icon the sidebar shows for this kind of device.
    pub fn icon(&self) -> &'static rune::Icon {
        match self.kind {
            DriveKind::Storage => &crate::icons::DRIVE,
            DriveKind::Optical => &crate::icons::DISC,
            DriveKind::Phone => &crate::icons::PHONE,
            DriveKind::Camera => &crate::icons::CAMERA,
        }
    }
}

/// A finished mount or unmount, ready for the app to act on.
pub struct Finished {
    /// The drive the command ran for, so the app can check the list still resolves it to
    /// `path` before opening it.
    pub id: String,
    pub action: DriveAction,
    /// The folder to open after mounting, or the folder to leave after unmounting.
    pub path: Option<PathBuf>,
    /// Why the command failed, when it did.
    pub error: Option<String>,
    /// The folder the window was in when opening this drive was asked for, for a mount a
    /// worker started. A mount that lands after the window moved elsewhere must not yank it
    /// back; `None` when no opening was asked for (or the job is not a mount).
    pub open_from: Option<PathBuf>,
}

/// What a frame's drive poll found.
#[derive(Default)]
pub struct DrivesPoll {
    /// Whether the sidebar's list or one of its rows changed.
    pub changed: bool,
    pub finished: Vec<Finished>,
    /// Mounts that vanished or moved between the previous list and this probe's: each old
    /// mountpoint, with the drive's new mountpoint when the same drive id remounted elsewhere
    /// and `None` when it is gone or unmounted. The watcher alone misses a drive pulled out
    /// from under its mountpoint (the empty folder a Linux mount leaves behind still looks
    /// present), so this diff is the reliable signal that the window is on a gone drive.
    pub gone_mounts: Vec<(PathBuf, Option<PathBuf>)>,
    /// Why the probe failed, when it failed for a new reason. A machine that cannot list its
    /// drives looks the same as one with none, so the app is told once rather than every probe.
    pub error: Option<String>,
    /// Whether a probe worked after a failure, so the app can drop its notice.
    pub cleared: bool,
}

struct Job {
    action: DriveAction,
    name: String,
    /// The folder the drive was mounted at when an unmount started.
    mountpoint: Option<PathBuf>,
    /// The folder the window was in when opening this drive was asked for. Set by
    /// `remember_open_from` once the mount worker is running, so it lands in `Finished`
    /// with the job that carries it and needs no state of its own in the app.
    open_from: Option<PathBuf>,
    result: Receiver<Result<Option<PathBuf>, String>>,
}

/// Wakes the window when the worker ends, including when it unwinds after a panic.
struct WakeOnDrop(Option<Waker>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake();
        }
    }
}

/// The mounts `old` had that `new` no longer has at the same place: a drive that disappeared
/// or unmounted, or the same drive id remounted at a new mountpoint. A drive that was never
/// mounted has nothing to leave, so it never appears here.
pub(crate) fn gone_mounts(old: &[Drive], new: &[Drive]) -> Vec<(PathBuf, Option<PathBuf>)> {
    old.iter()
        .filter_map(|drive| {
            let was = drive.mountpoint.as_ref()?;
            let now = new
                .iter()
                .find(|candidate| candidate.id == drive.id)
                .and_then(|candidate| candidate.mountpoint.as_ref());
            (now != Some(was)).then(|| (was.clone(), now.cloned()))
        })
        .collect()
}

/// Why a platform command failed: its stderr when it wrote one, its stdout otherwise.
///
/// The modules under `drives/` run `lsblk`, `diskutil` and PowerShell, which put the reason on
/// stderr and sometimes print it on stdout instead. A browser tab runs none of them.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn detail(output: &std::process::Output) -> String {
    let stderr = decode(&output.stderr);
    let stdout = decode(&output.stdout);
    let text = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    if text.is_empty() {
        "the command reported an error".to_owned()
    } else {
        text.to_owned()
    }
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
fn decode(bytes: &[u8]) -> String {
    windows::decode(bytes)
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The sidebar's drives.
///
/// A window starts with [`Drives::load`], which probes the machine once. `poll` refreshes it
/// every few seconds so a drive plugged in later appears without a restart.
#[derive(Default)]
pub struct Drives {
    drives: Vec<Drive>,
    /// When the last probe finished, so the next one waits out its refresh interval.
    checked: Option<Instant>,
    /// Consecutive probe failures, driving [`backoff_interval`]. Reset by a successful probe.
    probe_failures: u32,
    // A blank app (tests, the settings preview) has no machine to probe until it loads.
    active: bool,
    // Mount and unmount commands in flight, by drive id. One at a time per drive.
    jobs: HashMap<String, Job>,
    // At most one probe runs at a time. It does run while a command is in flight — a drive
    // plugged in or pulled out mid-mount must still land for the drives no command owns —
    // but a landing probe never overwrites a busy drive's row: that drive's own job result is
    // the newest word on it (`start` cancels any probe queued before the command started, and
    // `poll` exempts ids with a job in flight from a later probe's list). On `Latest`, so no
    // frame waits for `lsblk` or `diskutil`.
    probe: Latest<Result<Vec<Drive>, String>>,
    // The last probe's failure, until a probe works again. Kept so a repeated failure is
    // reported once.
    error: Option<String>,
    wake: Option<Waker>,
    #[cfg(test)]
    fixed: bool,
    #[cfg(test)]
    busy: HashMap<String, DriveAction>,
}

impl Drives {
    pub fn load() -> Drives {
        // The first frame starts the probe, once `setup` has attached its waker. A browser tab
        // has no drives, so it never probes and never starts a worker.
        Drives {
            active: !cfg!(target_arch = "wasm32"),
            ..Drives::default()
        }
    }

    /// A list that never probes or runs a command; the sidebar tests set this.
    #[cfg(test)]
    pub fn fixed(drives: Vec<Drive>) -> Drives {
        Drives {
            drives,
            checked: Some(Instant::now()),
            active: true,
            fixed: true,
            ..Drives::default()
        }
    }

    /// Marks a drive as busy without starting a worker, for the sidebar's busy-state tests.
    #[cfg(test)]
    pub fn fixed_busy(mut self, id: &str, action: DriveAction) -> Drives {
        self.busy.insert(id.to_owned(), action);
        self
    }

    /// The window's waker, so a probe or command that finishes wakes the frame that lands it.
    pub fn set_waker(&mut self, wake: Waker) {
        self.probe.set_waker(wake.clone());
        self.wake = Some(wake);
    }

    pub fn drives(&self) -> &[Drive] {
        &self.drives
    }

    pub fn is_empty(&self) -> bool {
        self.drives.is_empty()
    }

    pub fn find(&self, id: &str) -> Option<&Drive> {
        self.drives.iter().find(|drive| drive.id == id)
    }

    /// The work in flight for a drive, so its row can show a spinner instead of its action.
    pub fn busy(&self, id: &str) -> Option<DriveAction> {
        #[cfg(test)]
        if let Some(action) = self.busy.get(id) {
            return Some(*action);
        }
        self.jobs.get(id).map(|job| job.action)
    }

    /// Lands a finished probe or command, starts the next probe when one is due, and says
    /// whether the sidebar's list changed.
    pub fn poll(&mut self) -> DrivesPoll {
        #[cfg(test)]
        if self.fixed {
            return DrivesPoll::default();
        }
        if !self.active {
            return DrivesPoll::default();
        }
        let mut poll = DrivesPoll::default();

        if let Some(result) = self.probe.take() {
            self.checked = Some(Instant::now());
            match result {
                Ok(found) => {
                    self.probe_failures = 0;
                    poll.cleared = self.error.take().is_some();
                    // A drive with a mount or unmount in flight keeps the row the command
                    // started from: the probe may have read the machine before the command
                    // changed it, and the job landing just below patches that drive itself.
                    // Every other drive lands as probed, gone mounts included, so a drive
                    // pulled out while another mounts is still reported this frame.
                    let busy: std::collections::HashSet<&str> =
                        self.jobs.keys().map(String::as_str).collect();
                    let mut landed_list: Vec<Drive> = found
                        .into_iter()
                        .map(|drive| {
                            if busy.contains(drive.id.as_str())
                                && let Some(current) =
                                    self.drives.iter().find(|held| held.id == drive.id)
                            {
                                current.clone()
                            } else {
                                drive
                            }
                        })
                        .collect();
                    // A busy drive the probe no longer lists at all keeps its row too,
                    // until its own job lands and the next probe drops it for real.
                    for held in &self.drives {
                        if busy.contains(held.id.as_str())
                            && !landed_list.iter().any(|drive| drive.id == held.id)
                        {
                            landed_list.push(held.clone());
                        }
                    }
                    if landed_list != self.drives {
                        poll.gone_mounts = gone_mounts(&self.drives, &landed_list);
                        self.drives = landed_list;
                        poll.changed = true;
                    }
                }
                Err(error) => {
                    self.probe_failures = self.probe_failures.saturating_add(1);
                    if self.error.as_deref() != Some(error.as_str()) {
                        poll.error = Some(error.clone());
                        self.error = Some(error);
                    }
                }
            }
        }

        let mut landed = Vec::new();
        for (id, job) in std::mem::take(&mut self.jobs) {
            let answer = match job.result.try_recv() {
                Ok(answer) => Some(answer),
                Err(TryRecvError::Empty) => {
                    self.jobs.insert(id, job);
                    continue;
                }
                Err(TryRecvError::Disconnected) => None,
            };
            landed.push((id, job, answer));
        }
        for (id, job, answer) in landed {
            // The row's spinner goes whether the command worked or not, so the next frame
            // paints the result either way.
            poll.changed = true;
            self.checked = Some(Instant::now());
            // A probe started while this command ran may have read the machine before the
            // command changed it. The job's own answer (patched below) is newer than that
            // reading, so the probe is dropped rather than landing over the patch in a
            // later poll, now that its drive is no longer exempt as busy.
            self.probe.cancel();
            let result = answer.unwrap_or_else(|| {
                Err(format!(
                    "Could not {} “{}”: the command stopped unexpectedly.",
                    job.action.command(),
                    job.name
                ))
            });
            let (path, error) = match (job.action, result) {
                // `udisksctl` names the folder it mounted and macOS asks `diskutil info` in the
                // same worker; a platform that only says "mounted" has no folder to open yet.
                (DriveAction::Mount, Ok(Some(path))) => {
                    if let Some(drive) = self.drives.iter_mut().find(|drive| drive.id == id) {
                        drive.mountpoint = Some(path.clone());
                    }
                    (Some(path), None)
                }
                (DriveAction::Mount, Ok(None)) => (
                    None,
                    Some(format!(
                        "Mounted “{}” but could not find its folder.",
                        job.name
                    )),
                ),
                (DriveAction::Mount, Err(error)) => (None, Some(error)),
                // The command succeeded; leave the folder the drive was mounted at.
                (DriveAction::Unmount, Ok(_)) => {
                    if let Some(drive) = self.drives.iter_mut().find(|drive| drive.id == id) {
                        drive.mountpoint = None;
                    }
                    (job.mountpoint, None)
                }
                (DriveAction::Unmount, Err(error)) => (None, Some(error)),
            };
            poll.finished.push(Finished {
                id,
                action: job.action,
                path,
                error,
                open_from: job.open_from,
            });
        }

        let due = self
            .checked
            .is_none_or(|checked| checked.elapsed() >= self.refresh_interval());
        // A probe is due on its own cadence, jobs or no: landing one exempts the busy ids
        // (above), so a long mount no longer stalls discovery of every other drive.
        if due && !self.probe.is_pending() {
            self.start_probe();
        }
        poll
    }

    /// How long until the next probe should run, or `None` when this list never probes or a
    /// probe in flight will wake the window itself. A mount or unmount in flight does not
    /// stall the cadence: its own waker wakes the window when it lands, and the probe timer
    /// still fires for every other drive meanwhile.
    ///
    /// A resting window paints nothing, so nothing would call `poll` when a refresh comes due.
    /// The poll hook passes this to `Tx::wake_after`, and the frame it asks for starts the probe.
    pub fn next_refresh(&self) -> Option<Duration> {
        #[cfg(test)]
        if self.fixed {
            return None;
        }
        if !self.active || self.probe.is_pending() {
            return None;
        }
        Some(self.checked.map_or(Duration::ZERO, |checked| {
            self.refresh_interval().saturating_sub(checked.elapsed())
        }))
    }

    /// How long the next probe waits after the last one: [`REFRESH_EVERY`] on a healthy
    /// machine, backed off toward [`MAX_REFRESH_EVERY`] while probes keep failing.
    fn refresh_interval(&self) -> Duration {
        backoff_interval(self.probe_failures)
    }

    /// Records that opening this drive was asked for from `cwd`, for the mount worker already
    /// in flight for it. The app calls this when `mount` starts that worker (or finds it
    /// busy): the folder rides the job into `Finished`, where the app can tell a mount that
    /// lands after the window moved elsewhere from one that lands where it was asked for.
    /// A job that is not a mount, or none in flight (the drive was already mounted and opened
    /// at once), takes nothing.
    pub fn remember_open_from(&mut self, id: &str, cwd: &Path) {
        if let Some(job) = self.jobs.get_mut(id)
            && job.action == DriveAction::Mount
        {
            job.open_from = Some(cwd.to_path_buf());
        }
    }

    /// Mounts a drive if it is not mounted. A mounted drive answers with its folder at once;
    /// an unmounted one starts a worker and answers `None` while the row shows its spinner.
    pub fn mount(&mut self, id: &str) -> Result<Option<PathBuf>, String> {
        let Some(drive) = self.find(id).cloned() else {
            return Err("That drive is no longer plugged in.".to_owned());
        };
        if self.busy(id).is_some() {
            return Ok(None);
        }
        if let Some(path) = drive.mountpoint.clone() {
            return Ok(Some(path));
        }
        #[cfg(test)]
        if self.fixed {
            let path = std::env::temp_dir().join(format!("sheath-test-{id}"));
            if let Some(drive) = self.drives.iter_mut().find(|drive| drive.id == id) {
                drive.mountpoint = Some(path.clone());
            }
            return Ok(Some(path));
        }
        self.start(id, drive, DriveAction::Mount)?;
        Ok(None)
    }

    /// Unmounts a drive, answering with where it was mounted so the app can leave that folder.
    /// The answer is `None` while the worker runs and the row shows its spinner.
    pub fn unmount(&mut self, id: &str) -> Result<Option<PathBuf>, String> {
        let Some(drive) = self.find(id).cloned() else {
            return Err("That drive is no longer plugged in.".to_owned());
        };
        if self.busy(id).is_some() {
            return Ok(None);
        }
        if drive.mountpoint.is_none() {
            return Err(format!("“{}” is not mounted.", drive.name));
        }
        #[cfg(test)]
        if self.fixed {
            let path = drive
                .mountpoint
                .clone()
                .expect("the drive was checked as mounted");
            if let Some(drive) = self.drives.iter_mut().find(|drive| drive.id == id) {
                drive.mountpoint = None;
            }
            return Ok(Some(path));
        }
        self.start(id, drive, DriveAction::Unmount)?;
        Ok(None)
    }

    /// Runs the platform command off the UI thread. The answer lands in `poll`, which is where
    /// the list and the app's navigation change.
    fn start(&mut self, id: &str, drive: Drive, action: DriveAction) -> Result<(), String> {
        self.start_with(id, drive, action, move |drive| match action {
            DriveAction::Mount => platform::mount(&drive),
            DriveAction::Unmount => platform::unmount(&drive).map(|()| None),
        })
    }

    /// The worker plumbing, with the platform call passed in so a test can hold a real thread
    /// open and then release it.
    fn start_with<F>(
        &mut self,
        id: &str,
        drive: Drive,
        action: DriveAction,
        work: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Drive) -> Result<Option<PathBuf>, String> + Send + 'static,
    {
        // A probe that started before this command could land after it and put the old state
        // back, so the command's own result is the newest word on this drive. A probe still
        // queued is never run.
        self.probe.cancel();
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        let name = drive.name.clone();
        let mountpoint = drive.mountpoint.clone();
        let spawned = std::thread::Builder::new()
            .name("sheath-drive".to_owned())
            .spawn(move || {
                let _wake = WakeOnDrop(wake);
                let sender = tx;
                let answer = work(drive);
                let _ = sender.send(answer);
            });
        if let Err(error) = spawned {
            return Err(format!(
                "Could not {} “{}”: {error}",
                action.command(),
                name
            ));
        }
        self.jobs.insert(
            id.to_owned(),
            Job {
                action,
                name,
                mountpoint,
                open_from: None,
                result: rx,
            },
        );
        Ok(())
    }

    /// Reads the machine's drives on the shared worker pool. The frame that asks for it never
    /// waits, and a probe still queued when the next one is due is replaced.
    fn start_probe(&mut self) {
        self.probe.request((), |()| platform::probe());
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_panicking_worker_wakes_the_window() {
        let drive = Drive {
            id: "volume:stick".to_owned(),
            name: "Stick".to_owned(),
            device: "/dev/stick".to_owned(),
            mountpoint: None,
            kind: DriveKind::Storage,
        };
        let mut drives = Drives {
            drives: vec![drive.clone()],
            checked: Some(Instant::now()),
            active: true,
            ..Drives::default()
        };
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        drives.set_waker(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
        drives
            .start_with("volume:stick", drive, DriveAction::Mount, |_| {
                panic!("the worker blows up");
            })
            .expect("the worker starts");
        let mut woke = false;
        for _ in 0..400 {
            if wakes.load(Ordering::Relaxed) > 0 {
                woke = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(woke, "a panicking worker still wakes the window");
        let polled = drives.poll();
        assert_eq!(polled.finished.len(), 1, "the job lands as failed");
        assert!(polled.finished[0].error.is_some());
        assert!(drives.busy("volume:stick").is_none());
    }
}

#[cfg(test)]
mod tests;
