//! The list's own tests: a probe's refresh, and the commands a drive row runs.

use super::*;

/// Polls until the worker's answer lands, so a test reads it the way a frame does.
fn landed(drives: &mut Drives) -> DrivesPoll {
    (0..400)
        .find_map(|_| {
            let polled = drives.poll();
            if polled.finished.is_empty() {
                std::thread::sleep(Duration::from_millis(5));
                None
            } else {
                Some(polled)
            }
        })
        .expect("the worker's answer lands in a poll")
}

fn stick() -> Drive {
    Drive {
        id: "volume:stick".to_owned(),
        name: "Stick".to_owned(),
        device: "/dev/sdb1".to_owned(),
        mountpoint: None,
        kind: DriveKind::Storage,
    }
}

#[test]
fn a_resting_list_asks_for_the_frame_its_next_probe_needs() {
    // A live list keeps the window awake for the rest of its interval, and a worker in
    // flight asks for its own frame instead.
    let live = Drives {
        active: true,
        checked: Some(Instant::now()),
        ..Drives::default()
    };
    let wait = live
        .next_refresh()
        .expect("a list that just probed waits for the next one");
    assert!(wait <= REFRESH_EVERY && wait > Duration::ZERO, "{wait:?}");
    // A probe in flight holds one worker until the test lets it go, which is the pending state
    // the frame never waits on.
    let (release_tx, release_rx) = mpsc::channel();
    live.probe.request((), move |()| {
        release_rx.recv().expect("the test releases the probe");
        Ok(Vec::new())
    });
    assert_eq!(
        live.next_refresh(),
        None,
        "the probe's waker asks for the frame"
    );
    release_tx.send(()).expect("the test releases the probe");
}

/// Polls until a probe lands, the way a frame does. A landing stamps `checked`, which is how a
/// caller tells that the probe came back.
fn probed(drives: &mut Drives) -> DrivesPoll {
    let before = drives.checked;
    (0..400)
        .find_map(|_| {
            let polled = drives.poll();
            if drives.checked != before {
                Some(polled)
            } else {
                std::thread::sleep(Duration::from_millis(5));
                None
            }
        })
        .expect("the probe's answer lands in a poll")
}

#[test]
fn a_failed_probe_is_reported_once_and_cleared_by_the_next_success() {
    let mut drives = Drives {
        active: true,
        checked: Some(Instant::now()),
        ..Drives::default()
    };
    drives
        .probe
        .request((), |()| Err("lsblk: command not found".to_owned()));
    let poll = probed(&mut drives);
    assert_eq!(poll.error.as_deref(), Some("lsblk: command not found"));

    // The same failure again is not raised a second time: a dismissed notice stays dismissed.
    drives
        .probe
        .request((), |()| Err("lsblk: command not found".to_owned()));
    let poll = probed(&mut drives);
    assert!(poll.error.is_none(), "the same failure is already reported");

    drives.probe.request((), |()| Ok(Vec::new()));
    let poll = probed(&mut drives);
    assert!(poll.cleared, "a working probe clears the notice");
}

/// A broken probe tool backs off exponentially (capped) instead of re-forking every cadence,
/// and a successful probe puts the plain cadence back.
#[test]
fn repeated_probe_errors_back_off_until_a_success_resets_them() {
    assert_eq!(backoff_interval(0), REFRESH_EVERY);
    assert_eq!(backoff_interval(1), REFRESH_EVERY * 2);
    assert_eq!(backoff_interval(2), MAX_REFRESH_EVERY);
    assert_eq!(backoff_interval(9), MAX_REFRESH_EVERY);

    let mut drives = Drives {
        active: true,
        checked: Some(Instant::now()),
        ..Drives::default()
    };
    drives
        .probe
        .request((), |()| Err("lsblk: command not found".to_owned()));
    probed(&mut drives);
    let first_wait = drives
        .next_refresh()
        .expect("a backed-off list still schedules its next probe");
    assert!(
        first_wait > REFRESH_EVERY && first_wait <= MAX_REFRESH_EVERY,
        "{first_wait:?}"
    );

    drives
        .probe
        .request((), |()| Err("lsblk: command not found".to_owned()));
    probed(&mut drives);
    let second_wait = drives
        .next_refresh()
        .expect("the next probe is still scheduled");
    assert!(
        second_wait > first_wait,
        "{second_wait:?} after {first_wait:?}"
    );

    drives.probe.request((), |()| Ok(Vec::new()));
    probed(&mut drives);
    let cleared_wait = drives
        .next_refresh()
        .expect("a cleared list waits out the plain cadence");
    assert!(
        cleared_wait <= REFRESH_EVERY && cleared_wait > Duration::ZERO,
        "{cleared_wait:?}"
    );
}

#[test]
fn a_mount_worker_round_trip_clears_the_busy_row() {
    let path = PathBuf::from("/tmp/sheath-worker-stick");
    let drive = stick();
    let mut drives = Drives {
        drives: vec![drive.clone()],
        checked: Some(Instant::now()),
        active: true,
        ..Drives::default()
    };

    let (release_tx, release_rx) = mpsc::channel();
    let (started_tx, started_rx) = mpsc::channel();
    let worker_path = path.clone();
    drives
        .start_with("volume:stick", drive, DriveAction::Mount, move |_| {
            started_tx.send(()).expect("the test is still waiting");
            release_rx.recv().expect("the test releases the worker");
            Ok(Some(worker_path))
        })
        .expect("the worker starts");

    assert_eq!(
        drives.busy("volume:stick"),
        Some(DriveAction::Mount),
        "the row is busy while the worker is held"
    );
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the worker reaches its gate");
    release_tx.send(()).expect("the worker waits for this");

    let polled = landed(&mut drives);

    assert!(
        drives.busy("volume:stick").is_none(),
        "landing the answer clears the busy row"
    );
    assert_eq!(
        drives.find("volume:stick").and_then(Drive::path),
        Some(path.as_path()),
        "the mounted folder is in the list"
    );
    assert_eq!(polled.finished.len(), 1);
    assert_eq!(polled.finished[0].action, DriveAction::Mount);
    assert_eq!(polled.finished[0].path.as_deref(), Some(path.as_path()));
    assert!(polled.finished[0].error.is_none());
}

#[test]
fn a_failed_mount_clears_the_spinner_and_says_why() {
    let drive = stick();
    let mut drives = Drives {
        drives: vec![drive.clone()],
        checked: Some(Instant::now()),
        active: true,
        ..Drives::default()
    };
    drives
        .start_with("volume:stick", drive, DriveAction::Mount, |_| {
            Err("GDBus.Error: the drive is busy".to_owned())
        })
        .expect("the worker starts");

    let polled = landed(&mut drives);

    assert_eq!(
        drives.busy("volume:stick"),
        None,
        "a command that failed still clears the row's spinner"
    );
    assert_eq!(
        polled.finished[0].error.as_deref(),
        Some("GDBus.Error: the drive is busy")
    );
    assert_eq!(polled.finished[0].path, None, "there is no folder to open");
    assert!(
        drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "a failed mount leaves the drive as it was"
    );
}

/// Starts a mount worker for `drive` that waits at a gate, and returns the sender that lets
/// it go. The gate is reached before this returns, so the job is in flight and held.
fn gated_mount(drives: &mut Drives, drive: Drive, path: PathBuf) -> mpsc::Sender<()> {
    let (release_tx, release_rx) = mpsc::channel();
    let (started_tx, started_rx) = mpsc::channel();
    drives
        .start_with(&drive.id.clone(), drive, DriveAction::Mount, move |_| {
            started_tx.send(()).expect("the test is still waiting");
            release_rx.recv().expect("the test releases the worker");
            Ok(Some(path))
        })
        .expect("the worker starts");
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the worker reaches its gate");
    release_tx
}

fn mounted_drive(name: &str, mountpoint: PathBuf) -> Drive {
    Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint: Some(mountpoint),
        kind: DriveKind::Storage,
    }
}

/// A probe landing while a mount is in flight still lands for every other drive — a
/// remount elsewhere is reported gone-and-back this frame — but the busy drive's row is
/// exempt from the probe's list: its own job is the newest word on it, and lands after.
#[test]
fn a_probe_landing_during_a_job_leaves_the_busy_drive_to_its_job() {
    let other_old = PathBuf::from("/run/media/me/Other");
    let other_new = PathBuf::from("/run/media/me/Other-1");
    let worker_path = PathBuf::from("/run/media/me/Stick");
    let mut drives = Drives {
        drives: vec![stick(), mounted_drive("other", other_old.clone())],
        checked: Some(Instant::now()),
        active: true,
        ..Drives::default()
    };
    let release = gated_mount(&mut drives, stick(), worker_path.clone());
    assert_eq!(drives.busy("volume:stick"), Some(DriveAction::Mount));

    // The probe read the machine mid-command: the stick already mounted at a folder the
    // worker will not report, and the other drive remounted elsewhere.
    let probe_stick = mounted_drive("stick", PathBuf::from("/probe/stale-stick"));
    let probe_other = mounted_drive("other", other_new.clone());
    drives
        .probe
        .request((), move |()| Ok(vec![probe_stick, probe_other]));
    let polled = probed(&mut drives);

    assert_eq!(
        polled.gone_mounts,
        vec![(other_old, Some(other_new.clone()))],
        "the non-busy drive's remount lands during the job"
    );
    assert!(
        drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "the busy drive keeps its row; the probe's stale mount does not overwrite it"
    );
    assert_eq!(
        drives.find("volume:other").and_then(Drive::path),
        Some(other_new.as_path()),
        "the other drive moved to the probed mountpoint"
    );
    assert_eq!(
        drives.busy("volume:stick"),
        Some(DriveAction::Mount),
        "the job is still running after the probe landed"
    );

    release.send(()).expect("the test releases the worker");
    landed(&mut drives);
    assert_eq!(
        drives.find("volume:stick").and_then(Drive::path),
        Some(worker_path.as_path()),
        "the job's own answer patches the busy drive"
    );
}

/// The probe cadence does not stall on a job: `next_refresh` still schedules the next probe
/// and a due `poll` starts one, so discovery keeps up while a long command runs.
#[test]
fn probes_keep_their_cadence_while_a_job_runs() {
    let mut drives = Drives {
        drives: vec![stick()],
        checked: Some(Instant::now()),
        active: true,
        ..Drives::default()
    };
    let release = gated_mount(&mut drives, stick(), PathBuf::from("/run/media/me/Stick"));
    assert!(
        drives.next_refresh().is_some(),
        "a job in flight does not stall the probe timer"
    );

    drives.checked = Some(
        Instant::now()
            .checked_sub(REFRESH_EVERY)
            .expect("the test clock has run long enough"),
    );
    drives.poll();
    assert!(
        drives.probe.is_pending(),
        "a due poll starts a probe while the job runs"
    );
    drives.probe.cancel();

    release.send(()).expect("the test releases the worker");
    let polled = landed(&mut drives);
    assert_eq!(polled.finished.len(), 1, "the held mount still lands");
}

/// Perf bench (print-only): the wall time one platform probe takes through the poll path a
/// frame drives — backdate `checked` so a probe is due, start timing, poll until the landing
/// restamps `checked`. Run with:
/// `cargo test --release perf_drives_probe -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "perf bench: cargo test --release perf_drives_probe -- --ignored --nocapture --test-threads=1"]
fn perf_drives_probe() {
    let mut drives = Drives {
        active: true,
        checked: Some(Instant::now()),
        ..Drives::default()
    };
    let probe_once = |drives: &mut Drives| -> f64 {
        drives.checked = Some(
            Instant::now()
                .checked_sub(REFRESH_EVERY + Duration::from_secs(1))
                .expect("the test clock has run long enough"),
        );
        let before = drives.checked;
        let started = Instant::now();
        loop {
            drives.poll();
            if drives.checked != before {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        started.elapsed().as_secs_f64() * 1_000.0
    };
    for _ in 0..3 {
        probe_once(&mut drives);
    }
    let mut samples_ms: Vec<f64> = (0..15).map(|_| probe_once(&mut drives)).collect();
    samples_ms.sort_by(|a, b| a.partial_cmp(b).expect("probe durations are finite"));
    let median_ms = samples_ms[samples_ms.len() / 2];
    eprintln!(
        "perf_drives_probe median_ms={median_ms:.3} min_ms={:.3} max_ms={:.3} n={}",
        samples_ms[0],
        samples_ms[samples_ms.len() - 1],
        samples_ms.len()
    );
}
