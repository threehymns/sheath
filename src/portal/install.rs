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
    uninstall_with(&data_dir()?, portal_dir_env().as_deref())
}

/// Removes both files for a data folder and scan folder without resolving `portals.conf`:
/// removal never reads the configuration, so it does not need a config folder to exist.
fn uninstall_with(data: &Path, scan: Option<&Path>) -> Result<(), String> {
    uninstall_in(&paths_with(data, scan))
}

/// The files an install writes and an uninstall removes.
struct Paths {
    /// The `.portal` file, in the folder `xdg-desktop-portal` scans for backends.
    portal: PathBuf,
    /// The D-Bus service file, named after the bus name it activates.
    service: PathBuf,
    /// A `.portal` file an install in the data folder left behind, when the scan folder is
    /// somewhere else now: uninstalling takes it too, or a session that stops setting
    /// `XDG_DESKTOP_PORTAL_DIR` would resurrect a backend the user removed.
    legacy_portal: Option<PathBuf>,
    /// Whether the scan folder came from `XDG_DESKTOP_PORTAL_DIR`.
    from_env: bool,
}

/// Where an install puts its files, and where its `portals.conf` snippet belongs.
struct Layout {
    paths: Paths,
    /// The `portals.conf` to add the snippet to.
    conf: PathBuf,
}

/// The paths for a data folder and a scan folder: `Some` is the folder
/// `XDG_DESKTOP_PORTAL_DIR` names, `None` the data folder's own portals folder.
fn paths_with(data: &Path, scan: Option<&Path>) -> Paths {
    let service = service_file(data);
    let legacy = portal_file(data);
    match scan {
        Some(dir) => {
            let portal = dir.join(PORTAL_FILE);
            Paths {
                legacy_portal: (portal != legacy).then_some(legacy),
                portal,
                service,
                from_env: true,
            }
        }
        None => Paths {
            portal: legacy,
            service,
            legacy_portal: None,
            from_env: false,
        },
    }
}

/// The layout for a data folder, under the session as it stands.
fn layout(data: &Path) -> Result<Layout, String> {
    layout_with(data, portal_dir_env().as_deref())
}

/// The layout for a data folder and a scan folder: `Some` is the folder
/// `XDG_DESKTOP_PORTAL_DIR` names, `None` the data folder's own portals folder.
fn layout_with(data: &Path, scan: Option<&Path>) -> Result<Layout, String> {
    let paths = paths_with(data, scan);
    let conf = match scan {
        Some(dir) => conf_in(dir),
        None => portals_conf()?,
    };
    Ok(Layout { paths, conf })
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
/// manager that cannot be asked — no systemd user session — simply names nothing.
fn portal_dir_env() -> Option<PathBuf> {
    std::env::var_os("XDG_DESKTOP_PORTAL_DIR")
        .map(PathBuf::from)
        .and_then(absolute_dir)
        .or_else(manager_portal_dir)
}

fn absolute_dir(dir: PathBuf) -> Option<PathBuf> {
    dir.is_absolute().then_some(dir)
}

/// The scan folder in the systemd user manager's environment, when it can be asked.
fn manager_portal_dir() -> Option<PathBuf> {
    let output = std::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        .ok()?;
    portal_dir_of(&String::from_utf8_lossy(&output.stdout))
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
/// itself. `XDG_CURRENT_DESKTOP` is a colon-separated list, most specific first, and each
/// desktop's file name is lower-case.
fn conf_in(dir: &Path) -> PathBuf {
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    conf_for(dir, &desktops)
}

fn conf_for(dir: &Path, desktops: &str) -> PathBuf {
    for desktop in desktops.split(':').filter(|desktop| !desktop.is_empty()) {
        let path = dir.join(format!("{}-portals.conf", desktop.to_ascii_lowercase()));
        if path.is_file() {
            return path;
        }
    }
    dir.join("portals.conf")
}

/// The install, against a chosen layout, so a test can run it without touching the real folders.
fn install_in(layout: &Layout) -> Result<(), String> {
    write(&layout.paths.portal, &portal_body())?;
    write(&layout.paths.service, &service_body()?)?;
    println!("installed {}", layout.paths.portal.display());
    println!("installed {}", layout.paths.service.display());
    println!();
    println!("To make Sheath the file picker, add this to");
    println!("{}", layout.conf.display());
    println!();
    println!("[preferred]");
    // The key is the interface xdg-desktop-portal implements, not the short name: a file
    // choosing `FileChooser=sheath` is read as an unknown key and the picker is never asked.
    println!("org.freedesktop.impl.portal.FileChooser={ID}");
    println!();
    if layout.paths.from_env {
        println!(
            "XDG_DESKTOP_PORTAL_DIR points the portal at that folder, so the portal file went"
        );
        println!("there and the line above belongs in the portals.conf beside it.");
        println!();
    }
    // A backend in the data folder is only read by newer portals: installing successfully is
    // not the same as being selectable, so say what the install needs. A backend in the
    // session's own scan folder is the older arrangement and needs no such floor.
    if !layout.paths.from_env {
        println!("User-local backend definitions are read by xdg-desktop-portal 1.20.1 and later.");
        if let Some((major, minor, patch)) = portal_version()
            && (major, minor, patch) < (1, 20, 1)
        {
            println!(
                "This system has xdg-desktop-portal {major}.{minor}.{patch}, which will not list {ID}."
            );
        }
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

fn uninstall_in(paths: &Paths) -> Result<(), String> {
    let mut removals = vec![paths.portal.clone()];
    if let Some(legacy) = &paths.legacy_portal {
        removals.push(legacy.clone());
    }
    removals.push(paths.service.clone());
    let mut failures = Vec::new();
    for path in removals {
        match std::fs::remove_file(&path) {
            Ok(()) => println!("removed {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                println!("{} was not installed", path.display())
            }
            // Keep removing the other files: one path that cannot be removed must not leave
            // the rest of the installation behind.
            Err(error) => failures.push(format!("couldn’t remove {}: {error}", path.display())),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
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
fn portals_conf() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| crate::app::home_dir().map(|home| home.join(".config")))
        .ok_or_else(|| "neither XDG_CONFIG_HOME nor a home folder is set".to_owned())?;
    Ok(conf_in(&config.join("xdg-desktop-portal")))
}

/// The installed `xdg-desktop-portal`'s version, when it can say.
fn portal_version() -> Option<(u32, u32, u32)> {
    let output = std::process::Command::new("xdg-desktop-portal")
        .arg("--version")
        .output()
        .ok()?;
    version_of(&String::from_utf8_lossy(&output.stdout))
}

/// The first `major.minor.patch` in a version banner.
fn version_of(text: &str) -> Option<(u32, u32, u32)> {
    text.split(|character: char| !character.is_ascii_digit() && character != '.')
        .filter(|part| part.matches('.').count() == 2)
        .find_map(|part| {
            let mut numbers = part.split('.').map(str::parse::<u32>);
            Some((
                numbers.next()?.ok()?,
                numbers.next()?.ok()?,
                numbers.next()?.ok()?,
            ))
        })
}

fn portal_body() -> String {
    // An empty UseIn leaves the backend selectable on every desktop, not only the session's
    // own: the portals.conf snippet, not this file, is what opts a session in.
    format!(
        "[portal]\n\
         DBusName={BUS}\n\
         Interfaces=org.freedesktop.impl.portal.FileChooser\n\
         UseIn=\n"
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
