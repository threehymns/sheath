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
    let portal_body = portal_body();
    let service_body = service_body()?;
    write(&portal, &portal_body)?;
    write(&service, &service_body)?;
    println!("installed {}", portal.display());
    println!("installed {}", service.display());
    println!();
    println!("To make Sheath the file picker, add this to");
    println!("{}", portals_conf().display());
    println!();
    println!("[preferred]");
    // The key is the interface xdg-desktop-portal implements, not the short name: a file
    // choosing `FileChooser=sheath` is read as an unknown key and the picker is never asked.
    println!("org.freedesktop.impl.portal.FileChooser={ID}");
    println!();
    // A user-local backend definition is only read by newer portals, and never when the session
    // points the portal at another folder: installing successfully is not the same as being
    // selectable, so say what the install needs.
    println!("User-local backend definitions are read by xdg-desktop-portal 1.20.1 and later.");
    if let Some((major, minor, patch)) = portal_version()
        && (major, minor, patch) < (1, 20, 1)
    {
        println!(
            "This system has xdg-desktop-portal {major}.{minor}.{patch}, which will not list {ID}."
        );
    }
    if std::env::var_os("XDG_DESKTOP_PORTAL_DIR").is_some_and(|value| !value.is_empty()) {
        println!(
            "XDG_DESKTOP_PORTAL_DIR is set: the portal scans that folder instead of this one."
        );
    }
    println!();
    println!(
        "Restart xdg-desktop-portal, or log out and back in, so it reads the new configuration."
    );
    println!(
        "A sheath --portal backend that is already running is not restarted with it: stop that"
    );
    println!("process, or log out and back in, before relying on this installation.");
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
        assert_eq!(
            quote(Path::new("/home/a$b/sheath")),
            "\"/home/a$b/sheath\"",
            "D-Bus does not expand a dollar sign, so it is not escaped"
        );
    }

    /// The text a key-file reader hands on, after decoding the escapes [`escape`] writes.
    fn unescape(value: &str) -> String {
        let mut text = String::new();
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => text.push('\n'),
                Some('r') => text.push('\r'),
                Some('t') => text.push('\t'),
                Some(other) => text.push(other),
                None => text.push('\\'),
            }
        }
        text
    }

    #[test]
    fn a_path_with_quotes_newlines_and_backslashes_survives_the_service_file() {
        for path in [
            Path::new("/home/a\"b/sheath"),
            Path::new("/home/a\\b/sheath"),
            Path::new("/home/a\nb/sheath"),
            Path::new("/home/a\tb/sheath"),
            Path::new("/home/a\\\"\nb\\/sheath"),
        ] {
            let escaped = exec_path(path);
            assert!(
                !escaped.contains(['\n', '\r', '\t']),
                "{path:?} keeps its value on one line"
            );
            assert_eq!(
                unescape(&escaped),
                quote(path),
                "{path:?} is the argv word the backend is started with"
            );
        }
    }

    #[test]
    fn the_service_file_is_three_lines_whatever_the_path_holds() {
        let body = service_body().unwrap();
        assert_eq!(body.lines().count(), 3);
        assert!(
            body.lines().all(|line| !line.contains('\t')),
            "no field spills onto another line"
        );
    }

    #[test]
    fn a_version_banner_yields_its_numbers() {
        assert_eq!(version_of("xdg-desktop-portal 1.20.3"), Some((1, 20, 3)));
        assert_eq!(version_of("1.18.4-1"), Some((1, 18, 4)));
        assert_eq!(version_of("unknown"), None);
    }
}
