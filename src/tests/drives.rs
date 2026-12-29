use super::helpers::*;
use crate::drives::{Drive, DriveAction, DriveKind, Drives, Finished, gone_mounts};
use std::path::PathBuf;

#[test]
fn each_device_kind_has_its_own_icon() {
    let mut drive = unmounted("stick");
    assert_eq!(drive.icon().name, "sheath-drive");
    drive.kind = DriveKind::Optical;
    assert_eq!(drive.icon().name, "sheath-disc");
    drive.kind = DriveKind::Phone;
    assert_eq!(drive.icon().name, "sheath-phone");
    drive.kind = DriveKind::Camera;
    assert_eq!(drive.icon().name, "sheath-camera");
}

#[test]
fn a_mounted_phone_opens_its_gvfs_folder() {
    let dir = fixture();
    let mount = dir.path().join("alpha");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![Drive {
        id: "afc:00008130".to_owned(),
        name: "GM’s iPhone".to_owned(),
        device: "afc://00008130/".to_owned(),
        mountpoint: Some(mount.clone()),
        kind: DriveKind::Phone,
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        rt.find("drive-afc:00008130").is_some(),
        "a phone is listed beside drives"
    );
    click(&mut rt, "drive-afc:00008130");
    assert_eq!(
        rt.state.cwd, mount,
        "pressing a mounted phone opens its gvfs folder"
    );
}

fn mounted(name: &str, path: PathBuf) -> Drive {
    Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint: Some(path),
        kind: DriveKind::Storage,
    }
}

fn unmounted(name: &str) -> Drive {
    Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint: None,
        kind: DriveKind::Storage,
    }
}

fn finished_mount(path: PathBuf, open_from: Option<PathBuf>) -> Finished {
    Finished {
        id: "volume:stick".to_owned(),
        action: DriveAction::Mount,
        path: Some(path),
        error: None,
        open_from,
    }
}

#[test]
fn the_sidebar_lists_mounted_and_unmounted_drives() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![
        mounted("mounted", dir.path().join("alpha")),
        unmounted("stick"),
    ]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (row, _) = rt
        .presented("drive-volume:mounted")
        .expect("the mounted drive is on screen");
    let (button, _) = rt
        .presented("drive-unmount-volume:mounted")
        .expect("the mounted drive has an unmount button");
    assert!(
        button[0] >= row[0] + 40.0 && button[2] <= row[2],
        "the unmount button sits at the end of the row: {button:?} in {row:?}"
    );
    assert!(
        rt.find("drive-volume:stick").is_some(),
        "the unmounted drive is listed too"
    );
    assert!(
        rt.find("drive-unmount-volume:stick").is_none(),
        "only a mounted drive offers unmount"
    );

    click(&mut rt, "drive-volume:mounted");
    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "pressing a mounted drive opens its folder"
    );
}

#[test]
fn a_busy_drive_shows_a_spinner_instead_of_its_action() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![
        mounted("mounted", dir.path().join("alpha")),
        unmounted("stick"),
    ])
    .fixed_busy("volume:mounted", DriveAction::Unmount)
    .fixed_busy("volume:stick", DriveAction::Mount);
    let mut rt = runtime(app);
    rt.frame(0.0);

    assert!(
        rt.find("drive-busy-volume:mounted").is_some(),
        "a mounted drive being unmounted shows a spinner"
    );
    assert!(
        rt.find("drive-unmount-volume:mounted").is_none(),
        "the eject button gives way to the spinner"
    );
    assert!(
        rt.find("drive-busy-volume:stick").is_some(),
        "an unmounted drive being mounted shows a spinner"
    );

    click(&mut rt, "drive-volume:stick");
    assert_eq!(
        rt.state.drives.busy("volume:stick"),
        Some(DriveAction::Mount),
        "a press while busy starts no second mount"
    );
    assert!(
        rt.state
            .drives
            .find("volume:stick")
            .is_some_and(|drive| !drive.is_mounted()),
        "the busy unmounted drive stays put"
    );
}

#[test]
fn clicking_an_unmounted_drive_mounts_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![unmounted("stick")]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "drive-volume:stick");
    rt.frame(0.1);

    assert!(
        rt.state
            .drives
            .find("volume:stick")
            .is_some_and(Drive::is_mounted),
        "the press mounted the drive"
    );
    assert!(
        rt.find("drive-unmount-volume:stick").is_some(),
        "the row offers unmount once it is mounted"
    );
}

#[test]
fn the_unmount_button_unmounts_without_opening_the_drive() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted("mounted", dir.path().join("alpha"))]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "drive-unmount-volume:mounted");
    rt.frame(0.1);

    assert!(
        rt.state
            .drives
            .find("volume:mounted")
            .is_some_and(|drive| !drive.is_mounted()),
        "the button unmounted the drive"
    );
    assert!(
        rt.find("drive-volume:mounted").is_some(),
        "the drive keeps its row while it is unplugged"
    );
    assert!(
        rt.find("drive-unmount-volume:mounted").is_none(),
        "an unmounted drive no longer offers unmount"
    );
}

#[test]
fn unmounting_the_drive_the_window_is_in_leaves_it() {
    let dir = fixture();
    let mount = dir.path().join("alpha");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted("mounted", mount.clone())]);
    app.navigate(mount.clone());
    app.settle_scan();

    app.unmount_drive("volume:mounted");

    assert!(
        !app.cwd.starts_with(&mount),
        "the window leaves a folder that is about to go away: {}",
        app.cwd.display()
    );
}

#[test]
fn a_probe_that_finds_a_mounted_drive_gone_reports_its_old_mount() {
    let old_mount = PathBuf::from("/run/media/me/Backup");
    let old = vec![
        mounted("stick", old_mount.clone()),
        mounted("other", PathBuf::from("/run/media/me/Other")),
        unmounted("gone-unmounted"),
    ];
    // The mounted drive disappeared outright, the other is still where it was, and a drive
    // that was never mounted disappearing has no mount to leave.
    let new = vec![mounted("other", PathBuf::from("/run/media/me/Other"))];
    assert_eq!(gone_mounts(&old, &new), vec![(old_mount, None)]);

    // Still listed but unmounted is gone from its mountpoint too.
    let new = vec![unmounted("stick")];
    assert_eq!(
        gone_mounts(
            &[mounted("stick", PathBuf::from("/run/media/me/Backup"))],
            &new
        ),
        vec![(PathBuf::from("/run/media/me/Backup"), None)]
    );
}

#[test]
fn a_probe_that_finds_a_drive_remounted_elsewhere_reports_both_mounts() {
    let old_mount = PathBuf::from("/run/media/me/Backup");
    let new_mount = PathBuf::from("/run/media/me/Backup-1");
    let old = vec![mounted("stick", old_mount.clone())];
    let new = vec![mounted("stick", new_mount.clone())];
    assert_eq!(
        gone_mounts(&old, &new),
        vec![(old_mount.clone(), Some(new_mount))]
    );
    // The same mountpoint is not gone at all.
    assert!(gone_mounts(&old, &old).is_empty());
}

#[test]
fn a_finished_mount_does_not_yank_a_window_that_moved_during_the_mount() {
    let dir = fixture();
    let mount = dir.path().join("alpha");
    let somewhere_else = dir.path().join(".secret");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted("stick", mount.clone())]);

    // Opening the drive was asked for from the fixture folder; the window then moved on.
    app.navigate(somewhere_else.clone());
    app.settle_scan();
    app.finish_drive(finished_mount(
        mount.clone(),
        Some(dir.path().to_path_buf()),
    ));

    assert_eq!(
        app.cwd, somewhere_else,
        "a mount landing after the window moved does not pull it back"
    );
}

#[test]
fn a_finished_mount_opens_its_drive_when_the_window_stayed_put() {
    let dir = fixture();
    let mount = dir.path().join("alpha");
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted("stick", mount.clone())]);

    app.finish_drive(finished_mount(
        mount.clone(),
        Some(dir.path().to_path_buf()),
    ));
    app.settle_scan();

    assert_eq!(app.cwd, mount, "the asked-for mount opens its folder");
}

#[test]
fn a_finished_mount_does_not_open_a_folder_the_list_no_longer_resolves_to_the_drive() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = Drives::fixed(vec![mounted("stick", dir.path().join("alpha"))]);

    // The worker mounted at one folder, but the list resolves the drive to another (or the
    // drive is not in it at all): opening the worker's folder would be a guess.
    app.finish_drive(finished_mount(
        dir.path().join(".secret"),
        Some(dir.path().to_path_buf()),
    ));

    assert_eq!(app.cwd, dir.path().to_path_buf());
}

#[test]
fn a_window_on_a_remounted_drive_follows_it_keeping_the_rest_of_its_path() {
    let dir = fixture();
    let old_mount = dir.path().join("alpha");
    let new_mount = dir.path().join("beta");
    std::fs::create_dir(old_mount.join("sub")).unwrap();
    std::fs::create_dir_all(new_mount.join("sub")).unwrap();
    let mut app = app(&dir);
    app.navigate(old_mount.join("sub"));
    app.settle_scan();

    let moved = app.follow_gone_mounts(&[(old_mount, Some(new_mount.clone()))]);

    assert!(moved);
    assert_eq!(app.cwd, new_mount.join("sub"));
}

#[test]
fn a_window_on_a_gone_drive_leaves_it_but_a_window_elsewhere_stays_put() {
    let dir = fixture();
    let mount = dir.path().join("alpha");
    std::fs::create_dir(mount.join("sub")).unwrap();

    let mut leaving = app(&dir);
    leaving.navigate(mount.join("sub"));
    leaving.settle_scan();
    assert!(leaving.follow_gone_mounts(&[(mount.clone(), None)]));
    assert!(
        !leaving.cwd.starts_with(&mount),
        "the window leaves a drive that is gone: {}",
        leaving.cwd.display()
    );

    let mut app = app(&dir);
    let stayed = app.cwd.clone();
    assert!(!app.follow_gone_mounts(&[(mount.clone(), None)]));
    assert_eq!(app.cwd, stayed, "a window off the drive is not moved");
}
