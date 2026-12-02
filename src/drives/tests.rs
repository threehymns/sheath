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
