//! The command that takes a pane's shell to a folder, in each shell kind's own form, and
//! the quoting of paths that command needs. Split out of `layout` so the pane's own state
//! leaves room to grow; `layout` reaches these through `mod nav`.

#[cfg(has_engine)]
use crate::engine::ShellKind;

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
        ShellKind::Elvish => format!("cd {}\n", shell_quote_elvish(path)),
        ShellKind::Posix => format!("cd -- {}\n", shell_quote(path)),
    }
}

/// The navigation command as bytes: on Unix a POSIX or Elvish shell keeps the directory's
/// raw path bytes (a non-UTF-8 name must not be mangled by a lossy display conversion),
/// while other shells take the string form above, as Windows paths always could.
#[cfg(has_engine)]
pub(super) fn navigation_bytes(kind: ShellKind, dir: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    if matches!(kind, ShellKind::Posix | ShellKind::Elvish) {
        use std::os::unix::ffi::OsStrExt;
        let mut out: Vec<u8> = if kind == ShellKind::Elvish {
            b"cd ".to_vec()
        } else {
            b"cd -- ".to_vec()
        };
        out.extend(shell_quote_bytes(
            dir.as_os_str().as_bytes(),
            kind == ShellKind::Elvish,
        ));
        out.push(b'\n');
        return out;
    }
    navigation_command(kind, &dir.display().to_string()).into_bytes()
}

/// A path quoted at the byte level for a POSIX shell, or for Elvish when `elvish`: plain
/// bytes stay plain, anything else is single-quoted — POSIX-escaped (`'\''`), or with
/// quotes doubled for Elvish, whose single-quoted strings are literal.
#[cfg(has_engine)]
pub(super) fn shell_quote_bytes(path: &[u8], elvish: bool) -> Vec<u8> {
    let plain = !path.is_empty()
        && path.iter().all(|&b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_vec();
    }
    let mut out = vec![b'\''];
    for &b in path {
        if b == b'\'' {
            if elvish {
                // Elvish single quotes are literal (backslashes included); a doubled
                // quote is the only escape.
                out.extend(b"''");
            } else {
                out.extend(b"'\\''");
            }
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// A path quoted for Elvish: plain paths stay plain, anything else is single-quoted with
/// embedded quotes doubled — Elvish single-quoted strings are literal, backslashes
/// included, so doubling is the only escape.
#[cfg(has_engine)]
pub(super) fn shell_quote_elvish(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for PowerShell (a pane's Windows shell, and PowerShell wherever it runs):
/// plain paths stay plain, anything else is single-quoted with embedded quotes doubled,
/// which is PowerShell's escape. A comma is never plain: unquoted it would separate
/// arguments, and under `-LiteralPath` a quoted path is one path however it is spelled.
#[cfg(has_engine)]
pub(super) fn shell_quote_windows(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~' | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for the command processor: plain paths stay plain, anything else is
/// double-quoted, the quoting `cmd` reads.
#[cfg(has_engine)]
pub(super) fn shell_quote_cmd(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~' | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("\"{path}\"")
}

/// Whether a path needs no quoting at all: plain ASCII path characters only.
#[cfg(has_engine)]
pub(super) fn plain_path(path: &str) -> bool {
    !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        })
}

/// A path quoted for a POSIX shell, as `App` quotes the paths a drop types (the pane crate
/// cannot reach the app's copy): plain paths stay plain, anything else is single-quoted with
/// embedded quotes escaped the POSIX way.
#[cfg(has_engine)]
pub(super) fn shell_quote(path: &str) -> String {
    if plain_path(path) {
        return path.to_owned();
    }
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// A path quoted for fish: also single-quoted, but fish reads `\'` and `\\` inside single
/// quotes, so embedded quotes and backslashes are escaped there — the POSIX `'\''` form
/// unbalances a fish path that holds a backslash before a quote.
#[cfg(has_engine)]
pub(super) fn shell_quote_fish(path: &str) -> String {
    if plain_path(path) {
        return path.to_owned();
    }
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '\'' => quoted.push_str("\\'"),
            _ => quoted.push(ch),
        }
    }
    quoted.push('\'');
    quoted
}
