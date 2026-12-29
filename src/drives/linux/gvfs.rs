//! Phones and cameras on Linux through gvfs (`gio`).
//!
//! MTP devices (Android phones, tablets, media players), PTP cameras and iPhones do not appear
//! in `lsblk`: they are not block devices, and the kernel has no filesystem driver for them.
//! gvfs talks to them over USB and exposes their files under its FUSE mount
//! (`/run/user/<uid>/gvfs/...`), so a mounted phone is an ordinary folder that the rest of the
//! app can browse, copy from and copy into.
//!
//! `gio mount -li` lists the volumes each gvfs monitor offers and the mounts already active.
//! This module keeps the MTP, GPhoto2 (PTP) and AFC (iPhone/iPod) volumes and skips everything
//! else, so the USB stick `udisks2` also reports stays one row from `lsblk`. An iPhone shows up
//! on two monitors at once: GPhoto2 for its camera roll and AFC for its files. Those fold into
//! one phone row, with the AFC root (`afc://<uuid>/`) as the device to mount.
//!
//! `gio` is part of GLib and present on most desktop Linux installs. When it is missing, or
//! there is no session bus, the block drives from `lsblk` still list and this module finds no
//! devices instead of failing the probe.

use super::super::{Drive, DriveKind, detail};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Monitor {
    #[default]
    Other,
    Mtp,
    GPhoto2,
    Afc,
}

#[derive(Default)]
struct Block {
    label: String,
    monitor: Monitor,
    uri: String,
    uuid: String,
    unix_device: String,
    can_mount: bool,
    nested_mount: bool,
}

/// Whether this row is a gvfs device rather than a block volume.
pub(super) fn handles(drive: &Drive) -> bool {
    matches!(drive.kind, DriveKind::Phone | DriveKind::Camera)
        || drive.device.starts_with("mtp://")
        || drive.device.starts_with("gphoto2://")
        || drive.device.starts_with("afc://")
}

pub(super) fn probe() -> Vec<Drive> {
    let Ok(output) = Command::new("gio").args(["mount", "-li"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    drives_from(&String::from_utf8_lossy(&output.stdout), local_path)
}

pub(super) fn mount(drive: &Drive) -> Result<Option<PathBuf>, String> {
    let output = Command::new("gio")
        .args(["mount", &drive.device])
        .output()
        .map_err(|err| {
            format!(
                "Could not mount “{}”: {err}. gvfs (the gio tool) is needed to mount phones and cameras from here.",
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
    // `gio mount` starts the FUSE mount and returns; ask where gvfs exposed it while the work is
    // still off the UI thread.
    Ok(local_path(&drive.device))
}

pub(super) fn unmount(drive: &Drive) -> Result<(), String> {
    let output = Command::new("gio")
        .args(["mount", "-u", &drive.device])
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

/// The folder gvfs exposes `uri` at: `gio info` names it, and an older `gio` that prints no
/// local path still has the FUSE directory named after the URI.
fn local_path(uri: &str) -> Option<PathBuf> {
    if let Ok(output) = Command::new("gio").args(["info", uri]).output()
        && output.status.success()
        && let Some(path) = local_path_in(&String::from_utf8_lossy(&output.stdout))
    {
        return Some(path);
    }
    fuse_path(uri)
}

fn local_path_in(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let path = line.trim().strip_prefix("local path:")?.trim();
        (!path.is_empty() && path != "(null)" && path.starts_with('/')).then(|| PathBuf::from(path))
    })
}

/// gvfs names a mount's folder `<scheme>:host=<host>` under the session's gvfs directory.
fn fuse_path(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once("://")?;
    let host = rest.split(['/', '?']).next()?;
    if scheme.is_empty() || host.is_empty() {
        return None;
    }
    let runtime = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(format!("/run/user/{}", current_uid()?)),
    };
    let path = runtime.join("gvfs").join(format!("{scheme}:host={host}"));
    path.is_dir().then_some(path)
}

fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|meta| meta.uid())
}

/// One device gvfs reported, ready to become a sidebar row.
struct Candidate {
    id: String,
    name: String,
    kind: DriveKind,
    monitor: Monitor,
    /// The URI to mount: the activation root, or an iPhone's AFC root.
    uri: String,
    /// The mount's own URI when it is mounted, which is what unmounting takes.
    device: String,
    mounted: bool,
    unix_device: String,
    /// An iPhone's AFC uuid, for matching its GPhoto2 row; empty for other devices.
    serial: String,
}

fn drives_from(text: &str, mut path_of: impl FnMut(&str) -> Option<PathBuf>) -> Vec<Drive> {
    let found = candidates(text);
    // An iPhone is offered twice: GPhoto2 for the camera store, AFC for the phone's files.
    // The AFC row is the phone; drop the camera row for the same device when it is present.
    let afc_unix: HashSet<String> = found
        .iter()
        .filter(|c| c.monitor == Monitor::Afc)
        .map(|c| c.unix_device.clone())
        .filter(|device| !device.is_empty())
        .collect();
    let afc_serials: Vec<String> = found
        .iter()
        .filter(|c| c.monitor == Monitor::Afc)
        .map(|c| serial_key(&c.serial))
        .filter(|serial| !serial.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut drives = Vec::new();
    for candidate in found {
        if candidate.monitor == Monitor::GPhoto2
            && ((!candidate.unix_device.is_empty() && afc_unix.contains(&candidate.unix_device))
                || afc_serials
                    .iter()
                    .any(|serial| serial_key(&candidate.uri).contains(serial.as_str())))
        {
            continue;
        }
        if !seen.insert(candidate.id.clone()) {
            continue;
        }
        let mountpoint = if candidate.mounted {
            path_of(&candidate.device)
        } else {
            None
        };
        drives.push(Drive {
            id: candidate.id,
            name: candidate.name,
            device: candidate.device,
            mountpoint,
            kind: candidate.kind,
        });
    }
    drives
}

fn candidates(text: &str) -> Vec<Candidate> {
    let (blocks, mounts) = parse(text);
    let mut found = Vec::new();
    for block in blocks {
        let kind = match block.monitor {
            Monitor::Mtp | Monitor::Afc => DriveKind::Phone,
            Monitor::GPhoto2 => DriveKind::Camera,
            Monitor::Other => continue,
        };
        // An iPhone's own root is `afc://<uuid>/`, not the `:3` documents service gvfs lists as
        // its volume: mounting the root is what exposes the phone's media storage.
        let uri = match block.monitor {
            Monitor::Afc => {
                let uuid = block.uuid.trim();
                if uuid.is_empty() {
                    continue;
                }
                format!("afc://{uuid}/")
            }
            _ => block.uri.trim().to_owned(),
        };
        if uri.is_empty() {
            continue;
        }
        let matched = mounts.iter().find(|mount| same_uri(mount, &uri)).cloned();
        // A phone or camera mounts inside its own volume block; an iPhone's root mounts as a
        // separate top-level mount, and a mount of its documents volume (`:3`) does not mean
        // the phone's root is mounted.
        let mounted = matched.is_some() || (block.monitor != Monitor::Afc && block.nested_mount);
        if !mounted && !block.can_mount && block.monitor != Monitor::Afc {
            continue;
        }
        let name = match block.monitor {
            Monitor::Afc => block
                .label
                .strip_prefix("Documents on ")
                .or_else(|| block.label.strip_prefix("Media on "))
                .unwrap_or(block.label.as_str())
                .to_owned(),
            _ => block.label,
        };
        let id = match block.monitor {
            Monitor::Afc => format!("afc:{}", block.uuid.trim()),
            Monitor::GPhoto2 => uri_id("camera", &uri),
            _ => uri_id("mtp", &uri),
        };
        let device = matched.unwrap_or_else(|| uri.clone());
        let serial = if block.monitor == Monitor::Afc {
            block.uuid.trim().to_owned()
        } else {
            String::new()
        };
        found.push(Candidate {
            id,
            name,
            kind,
            monitor: block.monitor,
            uri,
            device,
            mounted,
            unix_device: block.unix_device,
            serial,
        });
    }
    found
}

/// The letters and digits of a serial, upper-cased, so an iPhone's hyphenated AFC uuid
/// (`00008130-0016…`) matches the same serial inside a GPhoto2 URI
/// (`gphoto2://Apple_Inc._iPhone_000081300016…/`).
fn serial_key(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_ascii_hexdigit())
        .map(|ch| ch.to_ascii_uppercase())
        .collect::<String>()
}

fn same_uri(a: &str, b: &str) -> bool {
    a.trim_end_matches('/')
        .eq_ignore_ascii_case(b.trim_end_matches('/'))
}

/// A stable row id from a URI: `<kind>:<host and path without trailing slash>`, the shape
/// `volume:<uuid>` already uses.
fn uri_id(kind: &str, uri: &str) -> String {
    let rest = uri
        .split_once("://")
        .map_or(uri, |(_, rest)| rest)
        .trim_end_matches('/');
    format!("{kind}:{rest}")
}

/// The `Volume(N): …` blocks and every `Mount(N): … -> URI` gvfs printed.
fn parse(text: &str) -> (Vec<Block>, Vec<String>) {
    let mut blocks: Vec<Block> = Vec::new();
    let mut mounts: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if let Some(label) = volume_head(line) {
            blocks.push(Block {
                label,
                ..Block::default()
            });
            open = true;
            continue;
        }
        if let Some(uri) = mount_uri(line) {
            mounts.push(uri);
            if open
                && line.starts_with(char::is_whitespace)
                && let Some(block) = blocks.last_mut()
            {
                block.nested_mount = true;
            }
        }
        let body = line.trim();
        let volume_type = body.starts_with("Type: GProxyVolume (");
        if !line.starts_with(char::is_whitespace) && !volume_type {
            open = false;
        }
        let Some(block) = blocks.last_mut().filter(|_| open) else {
            continue;
        };
        if let Some(rest) = body.strip_prefix("Type: GProxyVolume (GProxyVolumeMonitor")
            && let Some(name) = rest.strip_suffix(')')
        {
            block.monitor = match name {
                "MTP" => Monitor::Mtp,
                "GPhoto2" => Monitor::GPhoto2,
                "Afc" => Monitor::Afc,
                _ => Monitor::Other,
            };
        }
        // The block's own `uuid=` line, not the quoted `uuid:` nested under `ids:`.
        if let Some(value) = single_value(body, "uuid=") {
            block.uuid = value;
        }
        if let Some(value) = single_value(body, "activation_root=") {
            block.uri = value;
        }
        if body == "can_mount=1" {
            block.can_mount = true;
        }
        if let Some(value) = unix_device(body) {
            block.unix_device = value;
        }
    }
    (blocks, mounts)
}

fn volume_head(line: &str) -> Option<String> {
    let rest = line.strip_prefix("Volume(")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let label = rest[digits..].strip_prefix("):")?.trim();
    (!label.is_empty()).then(|| label.to_owned())
}

fn mount_uri(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("Mount(")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let rest = rest[digits..].strip_prefix("):")?;
    let (_, uri) = rest.split_once("->")?;
    let uri = uri.trim();
    (!uri.is_empty() && !uri.contains(char::is_whitespace)).then(|| uri.to_owned())
}

fn single_value(body: &str, key: &str) -> Option<String> {
    let value = body.strip_prefix(key)?;
    (!value.is_empty() && !value.contains(char::is_whitespace)).then(|| value.to_owned())
}

fn unix_device(body: &str) -> Option<String> {
    let rest = body.strip_prefix("unix-device:")?.trim();
    let value = rest.strip_prefix('\'')?.strip_suffix('\'')?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests;
