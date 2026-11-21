//! `sheath portal install` and `sheath portal uninstall`: the user-local files that make this
//! app the session's `FileChooser` backend.
//!
//! Both files are inert until the user names this backend in `portals.conf`; install prints the
//! snippet to add rather than editing that file, because which interfaces a session delegates is
//! the session's own choice.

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
    install_in(&data_dir()?)
}

/// Removes both files. A file that is already gone is not an error: the install may have been
/// removed by hand, and the request still did what it asked.
pub fn uninstall() -> Result<(), String> {
    uninstall_in(&data_dir()?)
}

/// The install, against a chosen data folder, so a test can run it without touching the real
/// one.
fn install_in(data: &Path) -> Result<(), String> {
    let portal = portal_file(data);
    let service = service_file(data);
    write(&portal, &portal_body())?;
    write(&service, &service_body()?)?;
    println!("installed {}", portal.display());
    println!("installed {}", service.display());
    println!();
    println!("To make Sheath the file picker, add this to");
    println!("~/.config/xdg-desktop-portal/portals.conf");
    println!();
    println!("[preferred]");
    // The key is the interface xdg-desktop-portal implements, not the short name: a file
    // choosing `FileChooser=sheath` is read as an unknown key and the picker is never asked.
    println!("org.freedesktop.impl.portal.FileChooser={ID}");
    Ok(())
}

fn uninstall_in(data: &Path) -> Result<(), String> {
    for path in [portal_file(data), service_file(data)] {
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
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(data));
    }
    crate::app::home_dir()
        .map(|home| home.join(".local").join("share"))
        .ok_or_else(|| "neither XDG_DATA_HOME nor a home folder is set".to_owned())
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
    Ok(format!(
        "[D-BUS Service]\n\
         Name={BUS}\n\
         Exec={} --portal\n",
        quote(&exe)
    ))
}

/// A path as the service file's `Exec` field reads it: quoted only when it has to be, with the
/// characters the shell-like split treats specially escaped.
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
        if c == '"' || c == '\\' || c == '$' || c == '`' {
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
mod tests {
    use super::*;

    #[test]
    fn the_portal_file_names_the_backend_and_its_one_interface() {
        let body = portal_body();
        assert!(body.contains("DBusName=org.freedesktop.impl.portal.desktop.sheath"));
        assert!(body.contains("Interfaces=org.freedesktop.impl.portal.FileChooser"));
    }

    #[test]
    fn the_service_file_runs_this_binary_as_the_backend() {
        let body = service_body().unwrap();
        assert!(body.contains("Name=org.freedesktop.impl.portal.desktop.sheath"));
        assert!(
            body.contains("--portal"),
            "the service file starts the headless backend, not a window"
        );
    }

    #[test]
    fn the_service_file_is_named_after_the_name_it_activates() {
        assert_eq!(service_file_name(), format!("{BUS}.service"));
    }

    #[test]
    fn install_writes_both_files_and_uninstall_removes_them() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let portal = portal_file(data);
        let service = service_file(data);

        install_in(data).unwrap();
        assert!(portal.is_file(), "the .portal file was written");
        assert!(service.is_file(), "the D-Bus service file was written");
        assert!(
            portal.starts_with(data),
            "nothing is written outside the data folder"
        );

        // Running install again replaces the files rather than failing.
        install_in(data).unwrap();

        uninstall_in(data).unwrap();
        assert!(!portal.exists() && !service.exists(), "both files are gone");
        uninstall_in(data).unwrap();
    }

    #[test]
    fn a_path_with_spaces_is_quoted_and_a_simple_one_is_not() {
        assert_eq!(quote(Path::new("/usr/bin/sheath")), "/usr/bin/sheath");
        assert_eq!(quote(Path::new("/home/a b/sheath")), "\"/home/a b/sheath\"");
    }
}
