//! The command that takes a pane's shell to a folder, in each shell kind's own form, and
//! the quoting of paths that command needs. Split out of `layout` so the pane's own state
//! leaves room to grow; `layout` reaches these through `mod nav`.

#[cfg(has_engine)]
use crate::engine::ShellKind;

/// How a shell reads a single-quoted path.
#[cfg(has_engine)]
#[derive(Clone, Copy)]
pub(super) enum Quote {
    Posix,
    Elvish,
    Fish,
}

/// The command that takes `kind`'s shell to `path`, in that shell's own form: PowerShell
/// gets `-LiteralPath` so wildcard characters in folder names stay literal, and `cmd`
/// gets `/d` so the change also switches drives.
#[cfg(has_engine)]
pub(super) fn navigation_command(kind: ShellKind, path: &str) -> String {
    match kind {
        ShellKind::PowerShell => {
            format!("Set-Location -LiteralPath {}\n", shell_quote_windows(path))
        }
        ShellKind::Cmd => format!("cd /d {}\n", shell_quote_cmd(path)),
        ShellKind::Elvish => format!("cd {}\n", quote_str(path, Quote::Elvish)),
        ShellKind::Posix => format!("cd -- {}\n", quote_str(path, Quote::Posix)),
    }
}

/// The navigation command as bytes: on Unix a POSIX or Elvish shell keeps the directory's
/// raw path bytes (a non-UTF-8 name must not be mangled by a lossy display conversion),
/// while other shells take the string form above, as Windows paths always could.
#[cfg(has_engine)]
pub(super) fn navigation_bytes(kind: ShellKind, dir: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    if matches!(kind, ShellKind::Posix | ShellKind::Elvish) {
        let (prefix, style) = if kind == ShellKind::Elvish {
            ("cd ", Quote::Elvish)
        } else {
            ("cd -- ", Quote::Posix)
        };
        return command_bytes(prefix, dir, style);
    }
    navigation_command(kind, &dir.display().to_string()).into_bytes()
}

/// The fish navigation command as bytes: on Unix the directory's raw path bytes survive a
/// non-UTF-8 name, as they do for POSIX and Elvish.
#[cfg(has_engine)]
pub(super) fn fish_navigation_bytes(dir: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        command_bytes("cd -- ", dir, Quote::Fish)
    }
    #[cfg(not(unix))]
    {
        format!(
            "cd -- {}\n",
            quote_str(&dir.display().to_string(), Quote::Fish)
        )
        .into_bytes()
    }
}

#[cfg(all(has_engine, unix))]
fn command_bytes(prefix: &str, dir: &std::path::Path, style: Quote) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut out = prefix.as_bytes().to_vec();
    out.extend(quote_bytes(dir.as_os_str().as_bytes(), style));
    out.push(b'\n');
    out
}

/// Whether a byte needs no quoting at all: plain ASCII path characters, plus the shell's own
/// extra safe characters.
#[cfg(has_engine)]
fn plain_byte(b: u8, extra: &[u8]) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'_' | b'@' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~'
        )
        || extra.contains(&b)
}

#[cfg(has_engine)]
fn plain(path: &[u8], extra: &[u8]) -> bool {
    !path.is_empty() && path.iter().all(|&b| plain_byte(b, extra))
}

/// A path quoted at the byte level: plain bytes stay plain, anything else is single-quoted
/// with the shell's own escape for a quote (and, for fish, a backslash).
#[cfg(has_engine)]
fn quote_bytes(path: &[u8], style: Quote) -> Vec<u8> {
    if plain(path, b"%,") {
        return path.to_vec();
    }
    let mut out = vec![b'\''];
    for &b in path {
        match (b, style) {
            (b'\'', Quote::Elvish) => out.extend(b"''"),
            (b'\'', Quote::Posix) => out.extend(b"'\\''"),
            (b'\'', Quote::Fish) => out.extend(b"\\'"),
            (b'\\', Quote::Fish) => out.extend(b"\\\\"),
            _ => out.push(b),
        }
    }
    out.push(b'\'');
    out
}

/// A path quoted for a POSIX, Elvish or fish shell, as a string.
#[cfg(has_engine)]
pub(super) fn quote_str(path: &str, style: Quote) -> String {
    String::from_utf8(quote_bytes(path.as_bytes(), style))
        .expect("quoting a UTF-8 path keeps it UTF-8")
}

/// A path quoted for PowerShell (a pane's Windows shell, and PowerShell wherever it runs):
/// plain paths stay plain, anything else is single-quoted with embedded quotes doubled,
/// which is PowerShell's escape. A comma is never plain: unquoted it would separate
/// arguments, and under `-LiteralPath` a quoted path is one path however it is spelled.
#[cfg(has_engine)]
pub(super) fn shell_quote_windows(path: &str) -> String {
    if plain(path.as_bytes(), b"%\\") {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for the command processor: plain paths stay plain, anything else is
/// caret-escaped so `cmd` reads every character literally. `%` and `!` are escaped too:
/// `cmd` expands `%VAR%` (and `!VAR!` under delayed expansion) even inside double quotes,
/// so the path is not double-quoted.
#[cfg(has_engine)]
pub(super) fn shell_quote_cmd(path: &str) -> String {
    if path.is_empty() {
        return "\"\"".to_owned();
    }
    if plain(path.as_bytes(), b"\\") {
        return path.to_owned();
    }
    let mut quoted = String::with_capacity(path.len() + 8);
    for ch in path.chars() {
        if !ch.is_ascii() || plain_byte(ch as u8, b"\\") {
            quoted.push(ch);
        } else {
            quoted.push('^');
            quoted.push(ch);
        }
    }
    quoted
}
