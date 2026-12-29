//! Linux drives through `lsblk` and `udisksctl`, plus phones and cameras through gvfs.
//!
//! A block drive counts as external when the kernel marks it removable or when it arrived over
//! USB. That keeps the boot disk, internal SATA disks and the loop devices out of the sidebar
//! while showing USB sticks, card readers and external enclosures, mounted or not. Optical
//! drives (`TYPE=rom`) are removable media even when the drive is built into the case, so they
//! are listed whenever a disc is in them.
//!
//! Phones, cameras and media players are not block devices; `gvfs` finds them and exposes their
//! files under its FUSE mount. See `gvfs` in the child module.

mod gvfs;

use super::{Drive, DriveKind, detail};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

pub(super) fn probe() -> Result<Vec<Drive>, String> {
    let output = Command::new("lsblk")
        // `PKNAME` names the disk a partition sits on. `TRAN` and `RM` are printed on the disk's
        // own row, not on its partitions', so the tree is what says whether a partition leaves
        // the machine.
        .args([
            "-P",
            "-o",
            "NAME,PKNAME,LABEL,UUID,MOUNTPOINT,RM,TRAN,TYPE,FSTYPE",
        ])
        .output()
        .map_err(|err| format!("Could not list drives: {err}"))?;
    if !output.status.success() {
        return Err(format!("Could not list drives: {}", detail(&output)));
    }
    let mut drives = parse(&String::from_utf8_lossy(&output.stdout));
    drives.extend(gvfs::probe());
    Ok(drives)
}

pub(super) fn mount(drive: &Drive) -> Result<Option<PathBuf>, String> {
    if gvfs::handles(drive) {
        return gvfs::mount(drive);
    }
    let output = Command::new("udisksctl")
        .args(["mount", "-b", &drive.device])
        .output()
        .map_err(|err| {
            format!(
                "Could not mount “{}”: {err}. udisks2 is needed to mount drives from here.",
                drive.name
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "Could not mount “{}”: {}",
            drive.name,
            detail(&output)
        ));
    }
    let parsed = mount_point(&String::from_utf8_lossy(&output.stdout), &drive.device);
    // A locale that translates `udisksctl`'s sentence leaves nothing to parse, though the
    // mount worked. Ask the machine where this device landed instead, as macOS re-queries
    // `diskutil info` after mounting; a probe that finds nothing leaves `None`, and the
    // caller reports the folder could not be found as it always has.
    Ok(parsed.or_else(|| match probe() {
        Ok(found) => mount_point_from(&found, &drive.device),
        Err(_) => None,
    }))
}

pub(super) fn unmount(drive: &Drive) -> Result<(), String> {
    if gvfs::handles(drive) {
        return gvfs::unmount(drive);
    }
    let output = Command::new("udisksctl")
        .args(["unmount", "-b", &drive.device])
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

/// `udisksctl mount` ends with `Mounted /dev/sdb1 at /run/media/me/Backup.`; a locale that
/// translates it leaves the refresh in `Drives` to find the folder instead.
fn mount_point(text: &str, device: &str) -> Option<PathBuf> {
    // Taking the prefix from the device name keeps a folder called "Look at Me" whole, where
    // the last " at " in the line would cut it in two.
    let prefix = format!("Mounted {device} at ");
    let path = text.trim_end().strip_prefix(&prefix)?;
    // One full stop closes the sentence. A folder may end in its own stop, which the message
    // then prints twice, so only the last one goes.
    let path = path.strip_suffix('.').unwrap_or(path);
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Where `device` is mounted in a fresh listing, for when `udisksctl`'s output could not be
/// parsed: the same device node the mount command was given, matched exactly.
fn mount_point_from(drives: &[Drive], device: &str) -> Option<PathBuf> {
    drives
        .iter()
        .find(|drive| drive.device == device)
        .and_then(|drive| drive.mountpoint.clone())
}

fn parse(text: &str) -> Vec<Drive> {
    let rows: Vec<Vec<(&str, String)>> = text.lines().map(fields).collect();
    // The disk, not each partition, is where the bus and the removable flag are printed. An
    // external enclosure often reports RM=0, so the disk's transport is what earns it a row.
    let mut external_disks = HashMap::new();
    for row in &rows {
        if value(row, "TYPE") == "disk" {
            external_disks.insert(
                value(row, "NAME"),
                external(value(row, "RM"), value(row, "TRAN")),
            );
        }
    }
    let mut drives: Vec<Drive> = Vec::new();
    for row in &rows {
        let kind = value(row, "TYPE");
        let optical = kind == "rom";
        if !matches!(kind, "part" | "disk" | "rom") || value(row, "FSTYPE").is_empty() {
            continue;
        }
        let on_a_bus = if optical {
            // A built-in optical drive is still removable media; a disc is listed whenever it
            // is in the drive.
            true
        } else if kind == "disk" {
            external(value(row, "RM"), value(row, "TRAN"))
        } else {
            external_disks
                .get(value(row, "PKNAME"))
                .copied()
                // `lsblk` only learned to print PKNAME in list mode in util-linux 2.35, so a
                // partition on an older one has no parent row to look up. Its own row still
                // carries the removable flag and transport it inherited from the disk, which
                // is what the fallback reads.
                .unwrap_or_else(|| external(value(row, "RM"), value(row, "TRAN")))
        };
        let name = value(row, "NAME");
        if !on_a_bus || name.is_empty() {
            continue;
        }
        let mountpoint = value(row, "MOUNTPOINT");
        // A hot-pluggable root disk is still the machine's own disk, not a place to eject.
        if mountpoint == "/" {
            continue;
        }
        let uuid = value(row, "UUID");
        let id = if uuid.is_empty() {
            format!("volume:{name}")
        } else {
            format!("volume:{uuid}")
        };
        if drives.iter().any(|drive| drive.id == id) {
            continue;
        }
        let label = value(row, "LABEL");
        drives.push(Drive {
            id,
            name: if label.is_empty() {
                name.to_owned()
            } else {
                label.to_owned()
            },
            device: format!("/dev/{name}"),
            mountpoint: (!mountpoint.is_empty()).then(|| PathBuf::from(mountpoint)),
            kind: if optical {
                DriveKind::Optical
            } else {
                DriveKind::Storage
            },
        });
    }
    drives
}

/// Whether a disk on this row leaves the machine: the kernel marks it removable, or it arrived
/// over USB rather than through a port inside the case.
fn external(removable: &str, transport: &str) -> bool {
    removable == "1" || transport == "usb"
}

fn value<'a>(row: &'a [(&str, String)], key: &str) -> &'a str {
    row.iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value.as_str())
        .unwrap_or("")
}

/// The `KEY="value"` pairs `lsblk -P` writes on one line.
fn fields(line: &str) -> Vec<(&str, String)> {
    let mut fields = Vec::new();
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start();
        let Some((key, after_key)) = trimmed.split_once('=') else {
            break;
        };
        let Some(after_quote) = after_key.strip_prefix('"') else {
            break;
        };
        // A label is UTF-8 and `lsblk` escapes its bytes one at a time, so a character such as
        // `é` arrives as `\xC3\xA9`. Decoding into a buffer of bytes keeps those halves
        // together; the finished buffer is the only place the text is UTF-8.
        let mut value: Vec<u8> = Vec::new();
        let mut ended = None;
        let mut chars = after_quote.char_indices();
        while let Some((at, ch)) = chars.next() {
            match ch {
                '"' => {
                    ended = Some(at + 1);
                    break;
                }
                '\\' => {
                    let Some((_, escaped)) = chars.next() else {
                        break;
                    };
                    if escaped == 'x' {
                        // `lsblk` writes a space in a label or mount point as `\x20`.
                        let high = chars.next().and_then(|(_, ch)| ch.to_digit(16));
                        let low = chars.next().and_then(|(_, ch)| ch.to_digit(16));
                        if let (Some(high), Some(low)) = (high, low) {
                            value.push((high * 16 + low) as u8);
                        }
                    } else {
                        let decoded = match escaped {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        };
                        let mut buffer = [0; 4];
                        value.extend_from_slice(decoded.encode_utf8(&mut buffer).as_bytes());
                    }
                }
                _ => {
                    let mut buffer = [0; 4];
                    value.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
                }
            }
        }
        let Some(end) = ended else {
            break;
        };
        fields.push((key, String::from_utf8_lossy(&value).into_owned()));
        rest = &after_quote[end..];
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unmounted_stick_is_listed_beside_a_mounted_one() {
        let text = concat!(
            "NAME=\"loop0\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"/snap/core\" RM=\"0\" TRAN=\"\" TYPE=\"loop\" FSTYPE=\"squashfs\"\n",
            "NAME=\"sda\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"0\" TRAN=\"sata\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sda1\" PKNAME=\"sda\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"/boot/efi\" RM=\"0\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"vfat\"\n",
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"Backup\" UUID=\"1A2B-3C4D\" MOUNTPOINT=\"/run/media/me/Backup\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"exfat\"\n",
            "NAME=\"sdc\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdc1\" PKNAME=\"sdc\" LABEL=\"Stick\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"vfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 2, "only the two removable drives: {drives:?}");
        assert_eq!(drives[0].id, "volume:1A2B-3C4D");
        assert_eq!(drives[0].name, "Backup");
        assert_eq!(drives[0].device, "/dev/sdb1");
        assert_eq!(
            drives[0].path(),
            Some(std::path::Path::new("/run/media/me/Backup"))
        );
        assert_eq!(drives[1].id, "volume:sdc1");
        assert_eq!(drives[1].name, "Stick");
        assert!(!drives[1].is_mounted(), "the stick waits to be mounted");
    }

    #[test]
    fn an_enclosure_that_reports_itself_fixed_is_found_by_its_disk() {
        // Many external USB disks report RM=0, and `lsblk` writes the bus on the disk's row
        // only: the partition's own line cannot say the drive leaves the machine.
        let text = concat!(
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"0\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"Big\" UUID=\"ABCD-1234\" MOUNTPOINT=\"/run/media/me/Big\" RM=\"0\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"ext4\"\n",
        );
        let drives = parse(text);
        assert_eq!(
            drives.len(),
            1,
            "the enclosure's volume is a drive: {drives:?}"
        );
        assert_eq!(drives[0].name, "Big");
        assert_eq!(drives[0].device, "/dev/sdb1");
    }

    #[test]
    fn a_partition_on_an_older_lsblk_is_found_without_a_parent_name() {
        // util-linux before 2.35 prints no PKNAME in list mode, so there is no parent row to
        // look up. The partition's own row still carries the removable flag and transport it
        // inherited from the disk, which is what the fallback reads; a fixed disk's partition
        // stays out.
        let text = concat!(
            "NAME=\"sda\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"0\" TRAN=\"sata\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sda1\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"/boot/efi\" RM=\"0\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"vfat\"\n",
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"\" LABEL=\"Backup\" UUID=\"1A2B-3C4D\" MOUNTPOINT=\"/run/media/me/Backup\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"exfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 1, "only the removable partition: {drives:?}");
        assert_eq!(drives[0].name, "Backup");
        assert_eq!(drives[0].device, "/dev/sdb1");
    }

    #[test]
    fn a_stick_formatted_without_a_partition_table_is_listed() {
        // A filesystem written straight to the disk has no partition row to carry its name.
        let text = "NAME=\"sdb\" PKNAME=\"\" LABEL=\"Stick\" UUID=\"\" MOUNTPOINT=\"/run/media/me/Stick\" RM=\"0\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"vfat\"\n";
        let drives = parse(text);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0].device, "/dev/sdb");
        assert_eq!(drives[0].name, "Stick");
    }

    #[test]
    fn an_optical_disc_is_listed_even_on_a_built_in_drive() {
        let text = concat!(
            "NAME=\"sr0\" PKNAME=\"\" LABEL=\"DVD-ROM\" UUID=\"2024-01-01-12-00-00-00\" MOUNTPOINT=\"/run/media/me/DVD-ROM\" RM=\"0\" TRAN=\"sata\" TYPE=\"rom\" FSTYPE=\"iso9660\"\n",
            "NAME=\"sr1\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"rom\" FSTYPE=\"\"\n",
        );
        let drives = parse(text);
        assert_eq!(
            drives.len(),
            1,
            "only the drive with a disc in it: {drives:?}"
        );
        assert_eq!(drives[0].name, "DVD-ROM");
        assert_eq!(drives[0].device, "/dev/sr0");
        assert_eq!(drives[0].kind, DriveKind::Optical);
        assert_eq!(
            drives[0].path(),
            Some(std::path::Path::new("/run/media/me/DVD-ROM"))
        );
    }

    #[test]
    fn a_usb_stick_is_storage_not_optical() {
        let text = concat!(
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"Stick\" UUID=\"\" MOUNTPOINT=\"/run/media/me/Stick\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"exfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0].kind, DriveKind::Storage);
    }

    #[test]
    fn a_mount_point_with_a_space_keeps_it() {
        let text = concat!(
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"My\\x20Disk\" UUID=\"\" MOUNTPOINT=\"/run/media/me/My\\x20Disk\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"exfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(drives[0].name, "My Disk");
        assert_eq!(
            drives[0].path(),
            Some(std::path::Path::new("/run/media/me/My Disk"))
        );
    }

    #[test]
    fn a_mount_point_is_read_from_udisks_output() {
        assert_eq!(
            mount_point("Mounted /dev/sdb1 at /run/media/me/Backup.\n", "/dev/sdb1"),
            Some(PathBuf::from("/run/media/me/Backup"))
        );
        // A folder named with " at " in it is one path, not the tail of a sentence.
        assert_eq!(
            mount_point(
                "Mounted /dev/sdb1 at /run/media/me/Look at Me.\n",
                "/dev/sdb1"
            ),
            Some(PathBuf::from("/run/media/me/Look at Me"))
        );
        // A folder whose own name ends in a stop keeps it: only the sentence's stop goes.
        assert_eq!(
            mount_point("Mounted /dev/sdb1 at /run/media/me/Backup..\n", "/dev/sdb1"),
            Some(PathBuf::from("/run/media/me/Backup."))
        );
        assert_eq!(mount_point("something else\n", "/dev/sdb1"), None);
    }

    #[test]
    fn a_translated_mount_message_falls_back_to_the_listing_by_device() {
        // A locale that translates `udisksctl`'s sentence leaves `mount_point` nothing to
        // read, but the mount worked: the fresh listing still says where the device landed.
        assert_eq!(
            mount_point("Monté /dev/sdb1 sur /run/media/me/Backup.\n", "/dev/sdb1"),
            None,
            "the translated sentence does not parse as English"
        );
        let text = concat!(
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"Backup\" UUID=\"1A2B-3C4D\" MOUNTPOINT=\"/run/media/me/Backup\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"exfat\"\n",
            "NAME=\"sdc1\" PKNAME=\"sdb\" LABEL=\"Stick\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"\" TYPE=\"part\" FSTYPE=\"vfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(
            mount_point_from(&drives, "/dev/sdb1"),
            Some(PathBuf::from("/run/media/me/Backup"))
        );
        assert_eq!(
            mount_point_from(&drives, "/dev/sdc1"),
            None,
            "a device the listing has unmounted has no folder to open"
        );
        assert_eq!(mount_point_from(&drives, "/dev/sdz9"), None);
    }

    #[test]
    fn an_escaped_character_that_takes_two_bytes_comes_back_whole() {
        let text = concat!(
            "NAME=\"sdb\" PKNAME=\"\" LABEL=\"\" UUID=\"\" MOUNTPOINT=\"\" RM=\"1\" TRAN=\"usb\" ",
            "TYPE=\"disk\" FSTYPE=\"\"\n",
            "NAME=\"sdb1\" PKNAME=\"sdb\" LABEL=\"Caf\\xC3\\xA9\" UUID=\"\" ",
            "MOUNTPOINT=\"/run/media/me/Caf\\xC3\\xA9\" RM=\"1\" TRAN=\"\" ",
            "TYPE=\"part\" FSTYPE=\"exfat\"\n",
        );
        let drives = parse(text);
        assert_eq!(drives[0].name, "Café");
        assert_eq!(
            drives[0].path(),
            Some(std::path::Path::new("/run/media/me/Café"))
        );
    }
}
