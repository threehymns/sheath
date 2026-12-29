//! macOS drives through `/Volumes` and `diskutil`.
//!
//! A mounted volume is only a drive when `diskutil info` says it is a local, non-virtual
//! external disk, or an optical disc (CD, DVD or Blu-ray), which is removable media even in a
//! drive built into the Mac. That keeps internal partitions, mounted disk images and network
//! shares out of the sidebar, and gives the row the disk identifier the unmount command wants.
//!
//! An external disk the user has unmounted no longer has an entry under `/Volumes`, so
//! `diskutil list external` finds it and `diskutil info` says which entries are volumes rather
//! than EFI partitions or APFS snapshots.
//!
//! Phones and PTP cameras do not mount as volumes on macOS, so they cannot be listed here.

use super::{Drive, DriveKind, detail};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn probe() -> Result<Vec<Drive>, String> {
    let mut drives = mounted();
    for (device, name, kind) in unmounted()? {
        if drives.iter().any(|drive| drive.device == device) {
            continue;
        }
        drives.push(Drive {
            id: format!("volume:{device}"),
            name,
            device,
            mountpoint: None,
            kind,
        });
    }
    Ok(drives)
}

pub(super) fn mount(drive: &Drive) -> Result<Option<PathBuf>, String> {
    let output = Command::new("diskutil")
        .arg("mount")
        .arg(&drive.device)
        .output()
        .map_err(|err| format!("Could not mount “{}”: {err}", drive.name))?;
    if !output.status.success() {
        return Err(format!(
            "Could not mount “{}”: {}",
            drive.name,
            detail(&output)
        ));
    }
    // `diskutil mount` does not reliably print where the volume landed, so ask for the mount
    // point here while the work is still off the UI thread. The next probe can confirm the list.
    let Some(info) = info(Path::new(&drive.device)) else {
        return Err(format!(
            "Mounted “{}” but could not read its folder.",
            drive.name
        ));
    };
    let path = field(&info, "Mount Point")
        .filter(|path| path.starts_with('/'))
        .map(PathBuf::from)
        .ok_or_else(|| format!("Mounted “{}” but could not find its folder.", drive.name))?;
    Ok(Some(path))
}

pub(super) fn unmount(drive: &Drive) -> Result<(), String> {
    // `diskutil unmount` takes either the mount point or the device node; prefer the folder so
    // the volume it names is the one the sidebar showed.
    let target = drive
        .path()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(&drive.device));
    // `Eject` unmounts a disc and opens the drive; `unmount` leaves the disc in place, which
    // is right for a drive whose volume is the mounted thing.
    let verb = if drive.kind == DriveKind::Optical {
        "eject"
    } else {
        "unmount"
    };
    let output = Command::new("diskutil")
        .arg(verb)
        .arg(&target)
        .output()
        .map_err(|err| format!("Could not unmount “{}”: {err}", drive.name))?;
    if !output.status.success() {
        return Err(format!(
            "Could not unmount “{}”: {}",
            drive.name,
            detail(&output)
        ));
    }
    Ok(())
}

fn mounted() -> Vec<Drive> {
    let Ok(entries) = std::fs::read_dir("/Volumes") else {
        return Vec::new();
    };
    let boot = std::fs::canonicalize("/").ok();
    let mut drives = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_symlink() || !path.is_dir() {
            continue;
        }
        let is_boot = std::fs::canonicalize(&path)
            .ok()
            .zip(boot.clone())
            .is_some_and(|(volume, boot)| volume == boot);
        if is_boot {
            continue;
        }
        let Some(fallback_name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        // `.timemachine` and the like are bookkeeping folders, not disks a user mounts.
        if fallback_name.starts_with('.') {
            continue;
        }
        let Some(info) = info(&path) else {
            // Network shares do not answer `diskutil info`; they are not local drives.
            continue;
        };
        let optical = is_optical(&info);
        // Older `diskutil` prints `Internal: Yes`; newer versions name the connection instead.
        let internal = field(&info, "Internal")
            .is_some_and(|internal| internal.eq_ignore_ascii_case("yes"))
            || field(&info, "Device Location")
                .is_some_and(|location| location.eq_ignore_ascii_case("internal"));
        if internal && !optical {
            continue;
        }
        // A mounted disk image is ejectable, but it is not an external disk or a disc.
        if !optical
            && field(&info, "Virtual")
                .is_some_and(|virtual_disk| virtual_disk.eq_ignore_ascii_case("yes"))
        {
            continue;
        }
        if field(&info, "Mounted").is_some_and(|mounted| mounted.eq_ignore_ascii_case("no")) {
            continue;
        }
        let Some(device) = field(&info, "Device Identifier").filter(|device| !device.is_empty())
        else {
            continue;
        };
        let name = field(&info, "Volume Name")
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("not applicable"))
            .unwrap_or(fallback_name);
        drives.push(Drive {
            id: format!("volume:{device}"),
            name,
            device,
            mountpoint: Some(path),
            kind: if optical {
                DriveKind::Optical
            } else {
                DriveKind::Storage
            },
        });
    }
    drives
}

/// External volumes that are not mounted. They have no entry in `/Volumes`, so their names
/// come from `diskutil info`. A `diskutil` that will not run or exits badly is a probe failure
/// the app reports, not an empty list that looks like a machine with no drives.
fn unmounted() -> Result<Vec<(String, String, DriveKind)>, String> {
    let output = Command::new("diskutil")
        .args(["list", "external"])
        .output()
        .map_err(|err| format!("Could not list drives: {err}"))?;
    if !output.status.success() {
        // A machine with no external disks is not a failed probe, whatever status `diskutil`
        // gives the empty listing. Look for that marker in the listing itself: `detail` prefers
        // stderr, so an unrelated warning there would otherwise hide it.
        let listed = String::from_utf8_lossy(&output.stdout);
        if listed.to_ascii_lowercase().contains("no external") {
            return Ok(Vec::new());
        }
        return Err(format!("Could not list drives: {}", detail(&output)));
    }
    let mut found = Vec::new();
    for identifier in identifiers(&String::from_utf8_lossy(&output.stdout)) {
        let Some(info) = info(Path::new(&identifier)) else {
            continue;
        };
        if field(&info, "Mounted").is_some_and(|mounted| mounted.eq_ignore_ascii_case("yes")) {
            continue;
        }
        if is_efi(&info) {
            continue;
        }
        let Some(name) = field(&info, "Volume Name")
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("not applicable"))
        else {
            continue;
        };
        // A container or partition table has a name but no filesystem to browse.
        if field(&info, "File System Personality").is_none_or(|kind| kind.is_empty()) {
            continue;
        }
        let kind = if is_optical(&info) {
            DriveKind::Optical
        } else {
            DriveKind::Storage
        };
        found.push((identifier, name, kind));
    }
    Ok(found)
}

/// Whether `diskutil info` describes an optical disc or drive. Those fields are printed only
/// for CDs, DVDs and Blu-rays.
fn is_optical(info: &str) -> bool {
    ["Optical Media Type", "Optical Drive Type"]
        .iter()
        .any(|key| {
            field(info, key).is_some_and(|kind| {
                !kind.is_empty() && !kind.eq_ignore_ascii_case("not applicable")
            })
        })
}

/// The volume identifiers in `diskutil list external`: a volume is `diskN sM`, with one `s`.
/// The whole disk, an EFI partition and an APFS snapshot (`diskN sMsN`) are not places to mount.
fn identifiers(text: &str) -> Vec<String> {
    let mut identifiers = BTreeSet::new();
    for line in text.lines() {
        if !line.starts_with(' ') {
            continue;
        }
        let Some(identifier) = line.split_whitespace().last() else {
            continue;
        };
        let Some(rest) = identifier.strip_prefix("disk") else {
            continue;
        };
        if rest.is_empty() || rest.matches('s').count() != 1 {
            continue;
        }
        if rest.chars().all(|ch| ch.is_ascii_digit() || ch == 's') {
            identifiers.insert(identifier.to_owned());
        }
    }
    identifiers.into_iter().collect()
}

fn is_efi(info: &str) -> bool {
    ["Partition Type", "Content (IOContent)"]
        .iter()
        .any(|key| field(info, key).is_some_and(|kind| kind.eq_ignore_ascii_case("efi")))
}

fn info(target: &Path) -> Option<String> {
    let output = Command::new("diskutil")
        .arg("info")
        .arg(target)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn field(info: &str, key: &str) -> Option<String> {
    info.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optical_media_is_found_by_its_drive_or_media_type() {
        let disc = concat!(
            "   Device Identifier:        disk4\n",
            "   Internal:                  Yes\n",
            "   Optical Drive Type:       CD-ROM, CD-R, CD-RW, DVD-ROM\n",
            "   Optical Media Type:       DVD-R\n",
        );
        assert!(is_optical(disc), "a built-in DVD drive is removable media");
        assert!(!is_optical(
            "   Device Identifier:        disk3s1\n   Internal:                  No\n"
        ));
    }

    #[test]
    fn a_listing_names_volumes_but_not_whole_disks_or_snapshots() {
        let text = concat!(
            "/dev/disk4 (external, physical):\n",
            "   #:                       TYPE NAME                    SIZE       IDENTIFIER\n",
            "   0:      GUID_partition_scheme                        *500.1 GB   disk4\n",
            "   1:                        EFI EFI                     209.7 MB   disk4s1\n",
            "   2:                 Apple_APFS Container disk5         499.9 GB   disk4s2\n",
            "/dev/disk5 (synthesized):\n",
            "   0:        APFS Container Scheme -                      +499.9 GB   disk5\n",
            "   1:                APFS Volume Backup                  499.9 GB   disk5s1\n",
            "   2:                APFS Snapshot com.apple.TimeMachine.2024-01 499.9 GB disk5s1s1\n",
        );
        assert_eq!(identifiers(text), ["disk4s1", "disk4s2", "disk5s1"]);
    }
}
