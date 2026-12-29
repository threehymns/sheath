//! Windows removable drives and optical discs through PowerShell.
//!
//! Windows gives a removable volume its drive letter when it is plugged in, so the list is the
//! mounted volumes themselves; unmounting is the shell's Eject verb. The verb returns before the
//! device is gone, so the worker waits for `Get-Volume` to stop reporting the letter (or, for a
//! disc, for the drive to stop reporting media).
//!
//! Optical drives are not disks in `Get-Disk`, so they come from `Win32_CDROMDrive`; a drive is
//! listed only while it holds a disc. Phones and cameras connect as Windows Portable Devices:
//! they have no drive letter and no filesystem path, which this app's path-based browser cannot
//! open, so they are not listed.

use super::{Drive, DriveKind, detail};
use std::path::PathBuf;
use std::process::Command;

/// The disks on a connection that leaves the machine, then the volumes Windows gave them. A
/// volume's own `DriveType` says `Fixed` for an external enclosure's disk, so the bus is what
/// tells it from the internal one; a USB stick and a card reader land in the same query. iSCSI
/// and Fibre Channel are left out: they are another machine's disks, not drives to eject.
const PROBE: &str = "Get-Disk | Where-Object { -not $_.IsBoot -and -not $_.IsSystem -and $_.BusType -in 'USB','SD','MMC','1394' } | Get-Partition | Get-Volume | Where-Object { $_.DriveLetter } | ForEach-Object { 'sheath-drive|{0}|{1}|{2}' -f $_.DriveLetter, $_.FileSystemLabel, $_.UniqueId }; Get-CimInstance Win32_CDROMDrive | Where-Object { $_.Drive -and $_.MediaLoaded } | ForEach-Object { 'sheath-optical|{0}|{1}|{2}' -f $_.Drive.Substring(0, 1), $_.VolumeName, $_.DeviceID }";

const DRIVE_PREFIX: &str = "sheath-drive|";
const OPTICAL_PREFIX: &str = "sheath-optical|";

/// How long an Eject may take to remove the volume before the worker reports a failure.
const EJECT_TIMEOUT_SECONDS: u64 = 30;

pub(super) fn probe() -> Result<Vec<Drive>, String> {
    let output = powershell(PROBE).map_err(|err| format!("Could not list drives: {err}"))?;
    Ok(parse(&output))
}

pub(super) fn mount(drive: &Drive) -> Result<Option<PathBuf>, String> {
    if drive.kind == DriveKind::Optical {
        return Err(format!(
            "“{}” is mounted by Windows when a disc is inserted.",
            drive.name
        ));
    }
    Err(format!(
        "“{}” is mounted by Windows when it is plugged in.",
        drive.name
    ))
}

pub(super) fn unmount(drive: &Drive) -> Result<(), String> {
    let Some(path) = drive.path() else {
        return Err(format!("“{}” is not mounted.", drive.name));
    };
    let root = path.display().to_string().replace('\'', "''");
    let letter = drive.device.trim_end_matches(':');
    if letter.is_empty() {
        return Err(format!("“{}” is not mounted.", drive.name));
    }
    // Eject is asynchronous: the verb starts the removal and returns. Keep the worker (and
    // therefore the row's spinner) alive until Windows stops listing the drive letter. An
    // optical drive keeps its letter when the disc comes out, so there the wait is for the
    // drive to stop reporting media. The timeout turns a stuck eject into an error instead of a
    // spinner that never ends.
    // Only a query that succeeds and finds the drive without media confirms the eject. A
    // failed query leaves the answer unknown, so the loop retries it until the deadline.
    let (gone, still_there) = if drive.kind == DriveKind::Optical {
        (
            format!(
                "$disc = @(); try {{ $disc = @(Get-CimInstance Win32_CDROMDrive -ErrorAction Stop | Where-Object {{ $_.Drive -eq '{letter}:' }}) }} catch {{ }}; if ($disc.Count -ge 1 -and $disc[0].MediaLoaded -eq $false) {{ exit 0 }}"
            ),
            "The disc did not eject in time.",
        )
    } else {
        (
            format!(
                "if (-not (Get-Volume -DriveLetter '{letter}' -ErrorAction SilentlyContinue)) {{ exit 0 }}"
            ),
            "The drive did not disappear after ejecting.",
        )
    };
    let script = format!(
        "$shell = New-Object -ComObject Shell.Application; \
         $item = $shell.Namespace(17).ParseName('{root}'); \
         if (-not $item) {{ Write-Error 'The drive is no longer available.'; exit 1 }}; \
         $item.InvokeVerb('Eject'); \
         $deadline = (Get-Date).AddSeconds({EJECT_TIMEOUT_SECONDS}); \
         while ((Get-Date) -lt $deadline) {{ \
             Start-Sleep -Milliseconds 200; \
             {gone} \
         }}; \
         Write-Error '{still_there}'; \
         exit 1"
    );
    powershell(&script)
        .map(|_| ())
        .map_err(|err| format!("Could not unmount “{}”: {err}", drive.name))
}

fn powershell(script: &str) -> Result<String, String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(detail(&output));
    }
    Ok(decode(&output.stdout))
}

/// Windows PowerShell 5.1 writes redirected output in the system OEM code page.
pub(super) fn decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let len = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
    let needed = unsafe {
        windows_sys::Win32::Globalization::MultiByteToWideChar(
            windows_sys::Win32::Globalization::CP_OEMCP,
            0,
            bytes.as_ptr(),
            len,
            std::ptr::null_mut(),
            0,
        )
    };
    if needed <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe {
        windows_sys::Win32::Globalization::MultiByteToWideChar(
            windows_sys::Win32::Globalization::CP_OEMCP,
            0,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            needed,
        )
    };
    if written <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    wide.truncate(written as usize);
    String::from_utf16_lossy(&wide)
}

fn parse(text: &str) -> Vec<Drive> {
    let mut drives = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (rest, kind) = if let Some(rest) = line.strip_prefix(DRIVE_PREFIX) {
            (rest, DriveKind::Storage)
        } else if let Some(rest) = line.strip_prefix(OPTICAL_PREFIX) {
            (rest, DriveKind::Optical)
        } else {
            continue;
        };
        let Some((letter, rest)) = rest.split_once('|') else {
            continue;
        };
        if letter.len() != 1 || !letter.as_bytes()[0].is_ascii_alphabetic() {
            continue;
        }
        let Some((label, unique)) = rest.rsplit_once('|') else {
            continue;
        };
        let id = if unique.is_empty() {
            format!("volume:{letter}")
        } else {
            format!("volume:{unique}")
        };
        if drives.iter().any(|drive: &Drive| drive.id == id) {
            continue;
        }
        drives.push(Drive {
            id,
            name: if label.is_empty() {
                if kind == DriveKind::Optical {
                    format!("{letter}: Disc")
                } else {
                    format!("{letter}: Drive")
                }
            } else {
                label.to_owned()
            },
            device: format!("{letter}:"),
            mountpoint: Some(PathBuf::from(format!("{letter}:\\"))),
            kind,
        });
    }
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_line_becomes_a_drive() {
        // What the probe prints: the letter, the label, then the volume's unique id, which
        // ends in a backslash of its own.
        let text = concat!(
            "sheath-drive|E|Backup|\\\\?\\Volume{1111-2222}\\\n",
            "sheath-drive|F||\\\\?\\Volume{3333-4444}\\\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 2, "{drives:?}");
        assert_eq!(drives[0].name, "Backup");
        assert_eq!(drives[0].device, "E:");
        assert_eq!(drives[0].path(), Some(std::path::Path::new("E:\\")));
        assert_eq!(drives[0].id, "volume:\\\\?\\Volume{1111-2222}\\");
        assert_eq!(
            drives[1].name, "F: Drive",
            "an unlabelled volume is named by its letter"
        );
    }

    #[test]
    fn an_optical_line_becomes_a_disc() {
        let text = concat!(
            "sheath-drive|E|Backup|\\\\?\\Volume{1111-2222}\\\n",
            "sheath-optical|D|DVD-VIDEO|SCSI\\CDROM&VEN_HL-DT-ST&PROD_DVD-ROM\\5&1\n",
            "sheath-optical|F||SCSI\\CDROM&VEN_EMPTY\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 3, "{drives:?}");
        assert_eq!(drives[0].kind, DriveKind::Storage);
        assert_eq!(drives[1].kind, DriveKind::Optical);
        assert_eq!(drives[1].name, "DVD-VIDEO");
        assert_eq!(drives[1].device, "D:");
        assert_eq!(drives[1].path(), Some(std::path::Path::new("D:\\")));
        assert_eq!(
            drives[2].name, "F: Disc",
            "an unnamed disc is named by its letter"
        );
    }

    #[test]
    fn a_label_with_a_bar_and_stray_lines_parse_cleanly() {
        let text = concat!(
            "Get-Disk : some warning\n",
            "sheath-drive|E|My | Backup|\\\\?\\Volume{1111-2222}\\\n",
            "stray|line|here\n",
            "sheath-drive|F|Photos|\\\\?\\Volume{3333-4444}\\\n",
        );
        let drives = parse(text);
        assert_eq!(drives.len(), 2, "{drives:?}");
        assert_eq!(drives[0].name, "My | Backup");
        assert_eq!(drives[0].id, "volume:\\\\?\\Volume{1111-2222}\\");
        assert_eq!(drives[1].name, "Photos");
    }
}
