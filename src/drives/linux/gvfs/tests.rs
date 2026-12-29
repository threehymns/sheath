//! The gvfs parser against captured `gio mount -li` output.

use super::*;

const PHONE: &str = "Volume(0): SAMSUNG Android\n\
    \x20\x20Type: GProxyVolume (GProxyVolumeMonitorMTP)\n\
    \x20\x20ids:\n\
    \x20\x20\x20unix-device: '/dev/bus/usb/001/013'\n\
    \x20\x20activation_root=mtp://SAMSUNG_SAMSUNG_Android_RQGL705T0NR/\n\
    \x20\x20can_mount=1\n";

const IPHONE: &str = "Volume(0): iPhone\n\
    \x20\x20Type: GProxyVolume (GProxyVolumeMonitorGPhoto2)\n\
    \x20\x20ids:\n\
    \x20\x20\x20unix-device: '/dev/bus/usb/001/005'\n\
    \x20\x20activation_root=gphoto2://Apple_Inc._iPhone_00008130001641411883401C/\n\
    \x20\x20can_mount=1\n\
    Volume(1): Documents on GM’s iPhone\n\
    \x20\x20Type: GProxyVolume (GProxyVolumeMonitorAfc)\n\
    \x20\x20ids:\n\
    \x20\x20\x20uuid: '00008130-001641411883401C'\n\
    \x20\x20uuid=00008130-001641411883401C\n\
    \x20\x20activation_root=afc://00008130-001641411883401C:3/\n\
    \x20\x20can_mount=1\n";

fn no_paths(_uri: &str) -> Option<PathBuf> {
    None
}

#[test]
fn an_unmounted_phone_is_a_phone_row() {
    let drives = drives_from(PHONE, no_paths);
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(drives[0].name, "SAMSUNG Android");
    assert_eq!(
        drives[0].device,
        "mtp://SAMSUNG_SAMSUNG_Android_RQGL705T0NR/"
    );
    assert_eq!(drives[0].kind, DriveKind::Phone);
    assert_eq!(drives[0].id, "mtp:SAMSUNG_SAMSUNG_Android_RQGL705T0NR");
    assert!(!drives[0].is_mounted());
}

#[test]
fn a_mounted_phone_resolves_its_gvfs_folder() {
    let mounted = format!(
        "{PHONE}  Mount(0): SAMSUNG Android -> mtp://SAMSUNG_SAMSUNG_Android_RQGL705T0NR/\n\
         Mount(1): mtp -> mtp://SAMSUNG_SAMSUNG_Android_RQGL705T0NR/\n"
    );
    let drives = drives_from(&mounted, |uri| {
        (uri == "mtp://SAMSUNG_SAMSUNG_Android_RQGL705T0NR/").then(|| {
            PathBuf::from("/run/user/1000/gvfs/mtp:host=SAMSUNG_SAMSUNG_Android_RQGL705T0NR")
        })
    });
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(
        drives[0].path(),
        Some(std::path::Path::new(
            "/run/user/1000/gvfs/mtp:host=SAMSUNG_SAMSUNG_Android_RQGL705T0NR"
        ))
    );
    assert_eq!(drives[0].kind, DriveKind::Phone);
}

#[test]
fn a_mounted_phone_that_cannot_remount_is_still_listed() {
    let mounted = "Volume(0): Pixel 7\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorMTP)\n\
        \x20\x20activation_root=mtp://Google_Pixel_7_1A2B/\n\
        \x20\x20can_mount=0\n\
        \x20\x20Mount(0): Pixel 7 -> mtp://Google_Pixel_7_1A2B/\n";
    let drives = drives_from(mounted, no_paths);
    assert_eq!(
        drives.len(),
        1,
        "a mounted volume is still a row: {drives:?}"
    );
    assert_eq!(drives[0].name, "Pixel 7");
    assert_eq!(drives[0].kind, DriveKind::Phone);
}

#[test]
fn a_refusing_or_rootless_phone_is_not_listed() {
    let refusing = "Volume(0): SAMSUNG Android\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorMTP)\n\
        \x20\x20activation_root=mtp://SAMSUNG_Android/\n\
        \x20\x20can_mount=0\n";
    assert!(drives_from(refusing, no_paths).is_empty());
    let rootless = "Volume(0): SAMSUNG Android\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorMTP)\n\
        \x20\x20can_mount=1\n";
    assert!(drives_from(rootless, no_paths).is_empty());
}

#[test]
fn a_ptp_camera_is_a_camera_row() {
    let camera = "Volume(0): Canon EOS R6\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorGPhoto2)\n\
        \x20\x20activation_root=gphoto2://%5Busb%3A001%2C014%5D/\n\
        \x20\x20can_mount=1\n";
    let drives = drives_from(camera, no_paths);
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(drives[0].name, "Canon EOS R6");
    assert_eq!(drives[0].device, "gphoto2://%5Busb%3A001%2C014%5D/");
    assert_eq!(drives[0].kind, DriveKind::Camera);
    assert_eq!(drives[0].id, "camera:%5Busb%3A001%2C014%5D");
}

#[test]
fn an_iphone_on_two_monitors_is_one_phone_row() {
    let drives = drives_from(IPHONE, no_paths);
    assert_eq!(
        drives.len(),
        1,
        "the camera leg folds into the phone: {drives:?}"
    );
    assert_eq!(drives[0].name, "GM’s iPhone");
    assert_eq!(
        drives[0].device, "afc://00008130-001641411883401C/",
        "the phone root, never the documents service"
    );
    assert_eq!(drives[0].kind, DriveKind::Phone);
    assert_eq!(drives[0].id, "afc:00008130-001641411883401C");
    assert!(!drives[0].is_mounted());
}

#[test]
fn a_mounted_iphone_is_marked_by_its_root_mount_not_its_documents_mount() {
    let mounted = format!("{IPHONE}Mount(2): GM’s iPhone -> afc://00008130-001641411883401C/\n");
    let drives = drives_from(&mounted, |uri| {
        (uri == "afc://00008130-001641411883401C/")
            .then(|| PathBuf::from("/run/user/1000/gvfs/afc:host=00008130-001641411883401C"))
    });
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(
        drives[0].path(),
        Some(std::path::Path::new(
            "/run/user/1000/gvfs/afc:host=00008130-001641411883401C"
        ))
    );
    assert_eq!(drives[0].kind, DriveKind::Phone);

    // Only the documents service is mounted: the phone root is not, so the row waits to
    // be mounted and opens the phone's own root when pressed.
    let docs = IPHONE.replace(
        "activation_root=afc://00008130-001641411883401C:3/\n  can_mount=1\n",
        "activation_root=afc://00008130-001641411883401C:3/\n  can_mount=0\n  Mount(1): Documents on GM’s iPhone -> afc://00008130-001641411883401C:3/\n",
    );
    let drives = drives_from(&docs, no_paths);
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert!(!drives[0].is_mounted());
    assert_eq!(drives[0].device, "afc://00008130-001641411883401C/");
}

#[test]
fn a_camera_beside_an_iphone_keeps_its_own_row() {
    let both = format!(
        "{IPHONE}Volume(2): Canon EOS R6\n\
         \x20\x20Type: GProxyVolume (GProxyVolumeMonitorGPhoto2)\n\
         \x20\x20activation_root=gphoto2://usb%3A001%2C014/\n\
         \x20\x20can_mount=1\n"
    );
    let drives = drives_from(&both, no_paths);
    assert_eq!(drives.len(), 2, "{drives:?}");
    assert_eq!(drives[0].kind, DriveKind::Phone);
    assert_eq!(drives[1].name, "Canon EOS R6");
    assert_eq!(drives[1].kind, DriveKind::Camera);
}

#[test]
fn a_phone_without_afc_is_the_camera_row() {
    let ptp_only = "Volume(0): iPhone\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorGPhoto2)\n\
        \x20\x20activation_root=gphoto2://Apple_Inc._iPhone_00008130001641411883401C/\n\
        \x20\x20can_mount=1\n";
    let drives = drives_from(ptp_only, no_paths);
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(drives[0].kind, DriveKind::Camera);
    assert_eq!(drives[0].name, "iPhone");
}

#[test]
fn other_gvfs_volumes_are_not_duplicated_as_devices() {
    let text = "Drive(0): CT2000T700SSD3\n\
        \x20\x20Type: GProxyDrive (GProxyVolumeMonitorUDisks2)\n\
        Volume(0): STEAM\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorUDisks2)\n\
        \x20\x20activation_root=file:///run/media/me/STEAM\n\
        \x20\x20can_mount=1\n\
        Volume(1): Backups\n\
        \x20\x20Type: GProxyVolume (GProxyVolumeMonitorSMB)\n\
        \x20\x20activation_root=smb://nas/backups/\n\
        \x20\x20can_mount=1\n";
    assert!(drives_from(text, no_paths).is_empty());
}

#[test]
fn two_afc_services_on_one_iphone_are_one_row() {
    let twice = format!(
        "{IPHONE}Volume(2): Documents on GM’s iPhone\n\
         \x20\x20Type: GProxyVolume (GProxyVolumeMonitorAfc)\n\
         \x20\x20uuid=00008130-001641411883401C\n\
         \x20\x20activation_root=afc://00008130-001641411883401C:4/\n\
         \x20\x20can_mount=1\n"
    );
    let drives = drives_from(&twice, no_paths);
    assert_eq!(drives.len(), 1, "{drives:?}");
    assert_eq!(drives[0].kind, DriveKind::Phone);
}

#[test]
fn the_local_path_is_read_from_gio_info() {
    let info = "display name: Pixel 7\n\
        type: directory\n\
        uri: mtp://Google_Pixel_7_1A2B/\n\
        local path: /run/user/1000/gvfs/mtp:host=Google_Pixel_7_1A2B\n";
    assert_eq!(
        local_path_in(info),
        Some(PathBuf::from(
            "/run/user/1000/gvfs/mtp:host=Google_Pixel_7_1A2B"
        ))
    );
    assert_eq!(local_path_in("uri: mtp://phone/\n"), None);
    assert_eq!(local_path_in("local path: (null)\n"), None);
}
