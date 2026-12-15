//! `sheath portal install` and `sheath portal uninstall`: the user-local files that make this
//! app the session's `FileChooser` backend.
//!
//! Both files are inert until the user names this backend in `portals.conf`; install prints the
//! snippet to add rather than editing that file, because which interfaces a session delegates is
//! the session's own choice. The `.portal` file goes in the folder `xdg-desktop-portal` scans
//! for backends, which is `$XDG_DESKTOP_PORTAL_DIR` when the session sets it — a growing number
//! of Wayland sessions do, pointing it at their own curated folder — and the data folder's
//! `xdg-desktop-portal/portals` otherwise. Writing to the data folder in that case would leave a
//! backend no portal ever lists, while the session's `default=` fallback answers the dialog
//! instead: an invisible one, when it cannot parent itself to the asking window. The
//! `portals.conf` the snippet belongs in is read from that same scan folder, so it is named
//! there instead of under the config home the portal would not consult.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The portal id, which is what `portals.conf` names and what the `.portal` file is called.
pub const ID: &str = "sheath";

/// The D-Bus name the backend owns.
pub const BUS: &str = "org.freedesktop.impl.portal.desktop.sheath";

/// The `.portal` file's name.
pub const PORTAL_FILE: &str = "sheath.portal";

/// The D-Bus service file's name. D-Bus only activates a name through a file named after that
/// name, so this has to be [`BUS`] with `.service` on the end.
fn service_file_name() -> String {
    format!("{BUS}.service")
}

/// Writes both files, replacing any earlier install, and prints what to add to `portals.conf`.
pub fn install() -> Result<(), String> {
    install_in(&layout(&data_dir()?)?)
}

/// Removes both files. A file that is already gone is not an error: the install may have been
/// removed by hand, and the request still did what it asked.
pub fn uninstall() -> Result<(), String> {
    uninstall_in(&layout(&data_dir()?)?)
}

/// Where an install puts its files, and where its `portals.conf` snippet belongs.
struct Layout {
    /// The `.portal` file, in the folder `xdg-desktop-portal` scans for backends.
    portal: PathBuf,
    /// The D-Bus service file, named after the bus name it activates.
    service: PathBuf,
    /// A `.portal` file an install in the data folder left behind, when the scan folder is
    /// somewhere else now: uninstalling takes it too, or a session that stops setting
    /// `XDG_DESKTOP_PORTAL_DIR` would resurrect a backend the user removed.
    legacy_portal: Option<PathBuf>,
    /// The folder `xdg-desktop-portal` scans, when `XDG_DESKTOP_PORTAL_DIR` named one:
    /// install reads its `portals.conf` from there. Held rather than resolved to that
    /// file, so resolving it — a folder listing — is install's alone to pay; uninstall
    /// never names a `portals.conf`.
    scan: Option<PathBuf>,
    /// Whether the scan folder came from `XDG_DESKTOP_PORTAL_DIR`.
    from_env: bool,
}

impl Layout {
    /// The `portals.conf` to add the snippet to, resolved when asked: in the scan
    /// folder when the session named one, else under the config home.
    fn conf(&self) -> PathBuf {
        match &self.scan {
            Some(dir) => conf_in(dir),
            None => portals_conf(),
        }
    }
}

/// How the scan-folder lookup ended. Only a completed query that found no folder set
/// ([`ScanFolder::Unset`]) takes the data-folder fallback: no answer within
/// [`MANAGER_WAIT`] must not guess a folder for install to write to, or for uninstall
/// to remove from while leaving the real one behind.
enum ScanFolder {
    Named(PathBuf),
    Unset,
    Unanswered,
}

/// The layout for a data folder, under the session as it stands.
fn layout(data: &Path) -> Result<Layout, String> {
    match portal_dir_env() {
        ScanFolder::Named(dir) => Ok(layout_with(data, Some(dir.as_path()))),
        ScanFolder::Unset => Ok(layout_with(data, None)),
        ScanFolder::Unanswered => Err(format!(
            "could not ask the user manager for XDG_DESKTOP_PORTAL_DIR within {} ms; \
             set XDG_DESKTOP_PORTAL_DIR or try again",
            MANAGER_WAIT.as_millis()
        )),
    }
}

/// The layout for a data folder and a scan folder: `Some` is the folder
/// `XDG_DESKTOP_PORTAL_DIR` names, `None` the data folder's own portals folder.
fn layout_with(data: &Path, scan: Option<&Path>) -> Layout {
    let service = service_file(data);
    let legacy = portal_file(data);
    match scan {
        Some(dir) => {
            let portal = dir.join(PORTAL_FILE);
            Layout {
                legacy_portal: (portal != legacy).then_some(legacy),
                portal,
                service,
                scan: Some(dir.to_path_buf()),
                from_env: true,
            }
        }
        None => Layout {
            portal: legacy,
            service,
            scan: None,
            legacy_portal: None,
            from_env: false,
        },
    }
}

/// `$XDG_DESKTOP_PORTAL_DIR`, when the session sets it to an absolute folder: the one folder
/// `xdg-desktop-portal` then scans for backends and reads its `portals.conf` from, in place of
/// both the data folder's portals and the config home's configuration. An empty or relative
/// value names nothing the portal could find from its own working directory, so it is ignored
/// the way [`data_dir`] ignores a relative `XDG_DATA_HOME`.
///
/// The session's own environment is read first, then the systemd user manager's: that is the
/// environment `xdg-desktop-portal.service` itself runs with, and a session that sets the
/// variable there for its services need not export it to the terminal install runs from. A
/// manager with no answer to give — no `systemctl`, or one that exits without naming the
/// variable — names nothing and the data folder's own portals folder is used; a manager
/// that does not answer within [`MANAGER_WAIT`] is [`ScanFolder::Unanswered`].
fn portal_dir_env() -> ScanFolder {
    match std::env::var_os("XDG_DESKTOP_PORTAL_DIR")
        .map(PathBuf::from)
        .and_then(absolute_dir)
    {
        Some(dir) => ScanFolder::Named(dir),
        None => manager_portal_dir(),
    }
}

fn absolute_dir(dir: PathBuf) -> Option<PathBuf> {
    (!dir.as_os_str().is_empty() && dir.is_absolute()).then_some(dir)
}

/// How long [`manager_portal_dir`] waits for the user manager to answer before giving
/// up on it. The manager is already running and this is one local
/// round trip, so it answers in milliseconds; 250 ms — as long as the stall a person
/// would call a freeze (`stall::LONG`), and a third of the 750 ms the launchers in
/// `app::paths` wait in `spawn_bounded` before handing a still-running child off to a
/// reaper thread — leaves a loaded machine generous headroom while keeping a manager
/// that never answers from stalling an install that only asked it a question.
const MANAGER_WAIT: Duration = Duration::from_millis(250);

/// The scan folder in the systemd user manager's environment, when it can be asked
/// within [`MANAGER_WAIT`]: the same spawn-and-poll shape as `spawn_bounded` in
/// `app::paths`, degrading to [`ScanFolder::Unanswered`] at the deadline instead of
/// waiting on `.output()` for as long as a manager that never answers takes to say so.
/// Stdout drains on its own thread throughout (a manager environment larger than the
/// pipe buffer blocks `systemctl` writing until something reads, and a reader that
/// starts only after exit never sees that exit), and the deadline kills the child
/// rather than handing it to a reaper: a writer blocked on the pipe would hold the
/// reaper forever.
fn manager_portal_dir() -> ScanFolder {
    let mut command = Command::new("systemctl");
    command
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // No `systemctl` to ask: no user manager holds a scan folder to find.
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return ScanFolder::Unset,
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return ScanFolder::Unanswered;
    };
    let (drained_tx, drained) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = drained_tx.send(buf);
    });
    let deadline = Instant::now() + MANAGER_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => {
                let buf = match drained.recv() {
                    Ok(buf) => buf,
                    Err(_) => return ScanFolder::Unanswered,
                };
                return match portal_dir_of(&String::from_utf8_lossy(&buf)) {
                    Some(dir) => ScanFolder::Named(dir),
                    None => ScanFolder::Unset,
                };
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return ScanFolder::Unanswered;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return ScanFolder::Unanswered,
        }
    }
}

/// The absolute `XDG_DESKTOP_PORTAL_DIR` in a `KEY=value` environment listing.
fn portal_dir_of(environment: &str) -> Option<PathBuf> {
    environment
        .lines()
        .filter_map(|line| line.strip_prefix("XDG_DESKTOP_PORTAL_DIR="))
        .map(PathBuf::from)
        .find_map(absolute_dir)
}

/// The `portals.conf` in a scan folder: the session's own `<desktop>-portals.conf` when one is
/// there, since the portal reads that one instead of the generic name, else `portals.conf`
/// itself. A folder that cannot be listed names the generic file.
fn conf_in(dir: &Path) -> PathBuf {
    let mut names: Vec<std::ffi::OsString> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name != "portals.conf" && name.ends_with("-portals.conf")
        })
        .collect();
    names.sort();
    names
        .first()
        .map(|name| dir.join(name))
        .unwrap_or_else(|| dir.join("portals.conf"))
}

/// The install, against a chosen layout, so a test can run it without touching the real folders.
fn install_in(layout: &Layout) -> Result<(), String> {
    write(&layout.portal, &portal_body())?;
    write(&layout.service, &service_body()?)?;
    println!("installed {}", layout.portal.display());
    println!("installed {}", layout.service.display());
    println!();
    println!("To make Sheath the file picker, add this to");
    println!("{}", layout.conf().display());
    println!();
    println!("[preferred]");
    // The key is the interface xdg-desktop-portal implements, not the short name: a file
    // choosing `FileChooser=sheath` is read as an unknown key and the picker is never asked.
    println!("org.freedesktop.impl.portal.FileChooser={ID}");
    println!();
    if layout.from_env {
        println!(
            "XDG_DESKTOP_PORTAL_DIR points the portal at that folder, so the portal file went"
        );
        println!("there and the line above belongs in the portals.conf beside it.");
        println!();
    }
    // A backend in the data folder is only read by newer portals: installing successfully is
    // not the same as being selectable, so say what the install needs. A backend in the
    // session's own scan folder is the older arrangement and needs no such floor.
    if !layout.from_env {
        println!("User-local backend definitions are read by xdg-desktop-portal 1.20.1 and later.");
        println!();
    }
    println!(
        "Restart xdg-desktop-portal, or log out and back in, so it reads the new configuration."
    );
    println!(
        "A sheath --portal backend that is already running is not restarted with it: stop that"
    );
    println!("process, or log out and back in, before relying on this installation.");
    Ok(())
}

fn uninstall_in(layout: &Layout) -> Result<(), String> {
    let mut paths = vec![layout.portal.clone()];
    if let Some(legacy) = &layout.legacy_portal {
        paths.push(legacy.clone());
    }
    paths.push(layout.service.clone());
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => println!("removed {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                println!("{} was not installed", path.display())
            }
            Err(error) => return Err(format!("couldn’t remove {}: {error}", path.display())),
        }
    }
    Ok(())
}

fn portal_file(data: &Path) -> PathBuf {
    data.join("xdg-desktop-portal")
        .join("portals")
        .join(PORTAL_FILE)
}

fn service_file(data: &Path) -> PathBuf {
    data.join("dbus-1")
        .join("services")
        .join(service_file_name())
}

fn data_dir() -> Result<PathBuf, String> {
    // The XDG spec ignores a relative `XDG_DATA_HOME`: installing under the working directory
    // would leave files the next run cannot find.
    if let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        return Ok(data);
    }
    crate::app::home_dir()
        .map(|home| home.join(".local").join("share"))
        .ok_or_else(|| "neither XDG_DATA_HOME nor a home folder is set".to_owned())
}

/// The `portals.conf` the desktop portal reads: under the session's config home, not always
/// `~/.config`.
fn portals_conf() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("xdg-desktop-portal")
        .join("portals.conf")
}

fn portal_body() -> String {
    format!(
        "[portal]\n\
         DBusName={BUS}\n\
         Interfaces=org.freedesktop.impl.portal.FileChooser\n"
    )
}

fn service_body() -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("couldn’t find this binary’s own path: {error}"))?;
    // The service file is text: a path whose bytes are not UTF-8 cannot be named in it, and a
    // lossy copy would start a different program.
    let exe = exe.to_str().ok_or_else(|| {
        "this binary’s path is not valid UTF-8, which a D-Bus service file cannot name".to_owned()
    })?;
    Ok(format!(
        "[D-BUS Service]\n\
         Name={BUS}\n\
         Exec={} --portal\n",
        exec_path(Path::new(exe))
    ))
}

/// A path as the service file's `Exec` field carries it: quoted for argv first, then escaped for
/// the key file the field lives in. The file's reader decodes its escapes before the shell-style
/// parser splits the command, so a quote, a newline or a backslash reaches the backend as the
/// path itself.
fn exec_path(path: &Path) -> String {
    escape(&quote(path))
}

/// Text as a key-file value: the reader turns `\n`, `\r`, `\t` and `\\` back into the characters
/// they stand for, so each one is doubled here and what it reads back is this text.
fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(c),
        }
    }
    escaped
}

/// A path as the service file's `Exec` field reads it: quoted only when it has to be. The field
/// uses shell-style quoting without expansion, so only the quote and the backslash are escaped;
/// a `$` or a backtick is an ordinary character to D-Bus.
fn quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    let simple = text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+@".contains(c));
    if simple {
        return text.into_owned();
    }
    let mut quoted = String::from("\"");
    for c in text.chars() {
        if c == '"' || c == '\\' {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

fn write(path: &Path, body: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("couldn’t create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, body)
        .map_err(|error| format!("couldn’t write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests;
