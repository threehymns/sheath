use crate::vfs::Metadata;
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Local};

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let mut text = format!("{value:.1}");
    // A value just below the next unit rounds up to 1024.0 of this one; show it in the larger
    // unit instead of "1024 KB".
    if text == "1024.0" && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
        text = format!("{value:.1}");
    }
    let text = text.trim_end_matches(".0");
    format!("{text} {}", UNITS[unit])
}

// `now` is read once per frame by the caller: a row's label must not cost a timezone lookup.
pub fn table_time(time: Option<SystemTime>, now: DateTime<Local>) -> String {
    let Some(time) = time else {
        return "—".into();
    };
    let when: DateTime<Local> = time.into();
    let days = now
        .date_naive()
        .signed_duration_since(when.date_naive())
        .num_days();
    if days == 0 {
        format!("Today, {}", when.format("%H:%M"))
    } else if days == 1 {
        format!("Yesterday, {}", when.format("%H:%M"))
    } else if when.year() == now.year() {
        format!("{} {}", when.format("%b"), when.day())
    } else {
        format!("{} {}, {}", when.format("%b"), when.day(), when.year())
    }
}

pub fn full_time(time: Option<SystemTime>) -> String {
    let Some(time) = time else {
        return "—".into();
    };
    let when: DateTime<Local> = time.into();
    format!(
        "{} {}, {} at {}",
        when.format("%b"),
        when.day(),
        when.year(),
        when.format("%H:%M")
    )
}

/// The extension of `name`, without its dot, as written. `None` when the name has none.
pub(crate) fn extension(name: &str) -> Option<&str> {
    Path::new(name).extension().and_then(|ext| ext.to_str())
}

fn is_any(ext: &str, known: &[&str]) -> bool {
    known
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

pub(crate) fn kind_for_extension(is_dir: bool, is_symlink: bool, ext: Option<&str>) -> String {
    if is_dir {
        return if is_symlink {
            "Folder alias".into()
        } else {
            "Folder".into()
        };
    }
    if is_symlink {
        return "Alias".into();
    }
    let Some(ext) = ext.filter(|ext| !ext.is_empty()) else {
        return "Document".into();
    };
    let known = if is_any(ext, &["md", "markdown"]) {
        "Markdown document"
    } else if is_any(ext, &["txt", "log"]) {
        "Text document"
    } else if is_any(ext, &["rs"]) {
        "Rust source"
    } else if is_any(ext, &["ts", "tsx"]) {
        "TypeScript source"
    } else if is_any(ext, &["js", "jsx", "mjs", "cjs"]) {
        "JavaScript source"
    } else if is_any(ext, &["py"]) {
        "Python source"
    } else if is_any(ext, &["go"]) {
        "Go source"
    } else if is_any(ext, &["swift"]) {
        "Swift source"
    } else if is_any(ext, &["c", "h"]) {
        "C source"
    } else if is_any(ext, &["cc", "cpp", "hpp"]) {
        "C++ source"
    } else if is_any(ext, &["json"]) {
        "JSON file"
    } else if is_any(ext, &["toml"]) {
        "TOML file"
    } else if is_any(ext, &["yaml", "yml"]) {
        "YAML file"
    } else if is_any(ext, &["png"]) {
        "PNG image"
    } else if is_any(ext, &["jpg", "jpeg"]) {
        "JPEG image"
    } else if is_any(ext, &["gif"]) {
        "GIF image"
    } else if is_any(ext, &["webp"]) {
        "WebP image"
    } else if is_any(ext, &["bmp"]) {
        "BMP image"
    } else if is_any(ext, &["avif"]) {
        "AVIF image"
    } else if is_any(ext, &["heic", "heif"]) {
        "HEIC image"
    } else if is_any(ext, &["tif", "tiff"]) {
        "TIFF image"
    } else if is_any(ext, &["ico"]) {
        "Icon"
    } else if is_any(ext, &["svg"]) {
        "SVG image"
    } else if is_any(ext, &["pdf"]) {
        "PDF document"
    } else if is_any(ext, &["zip"]) {
        "ZIP archive"
    } else if is_any(ext, &["apk"]) {
        "Android package"
    } else if is_any(ext, &["tar"]) {
        "Tar archive"
    } else if is_any(ext, &["tgz", "gz", "xz", "zst"]) {
        "Archive"
    } else if is_any(ext, &["mp3", "wav", "flac", "ogg"]) {
        "Audio"
    } else if is_any(ext, &["mp4", "mov", "mkv", "webm"]) {
        "Video"
    } else if is_any(ext, &["sh", "bash", "zsh", "fish"]) {
        "Shell script"
    } else if is_any(ext, &["css", "scss"]) {
        "Stylesheet"
    } else if is_any(ext, &["html", "htm"]) {
        "HTML document"
    } else {
        return format!("{} file", ext.to_ascii_uppercase());
    };
    known.into()
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn kind(name: &str, is_dir: bool, is_symlink: bool) -> String {
    kind_for_extension(is_dir, is_symlink, extension(name))
}

#[cfg(unix)]
pub(crate) fn unix_permissions(mode: u32, kind: char) -> String {
    let mut out = String::with_capacity(20);
    out.push(kind);
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        out.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        out.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }
    let mut chars: Vec<char> = out.chars().collect();
    // Setuid, setgid and sticky replace the execute mark they ride on: lowercase when execute
    // is allowed, uppercase when it is not, as `ls -l` writes them.
    for (bit, index, set, unset) in [
        (0o4000, 3, 's', 'S'),
        (0o2000, 6, 's', 'S'),
        (0o1000, 9, 't', 'T'),
    ] {
        if mode & bit != 0 {
            chars[index] = if chars[index] == 'x' { set } else { unset };
        }
    }
    let perms: String = chars.into_iter().collect();
    format!("{perms} · {:03o}", mode & 0o7777)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn permissions(meta: &Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        let kind = if meta.is_dir() {
            'd'
        } else if meta.file_type().is_symlink() {
            'l'
        } else {
            '-'
        };
        unix_permissions(mode, kind)
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            "Read-only".into()
        } else {
            "Read & write".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_the_largest_unit_that_fits() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1 KB");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(5 * 1024 * 1024), "5 MB");
        assert_eq!(size(3 * 1024 * 1024 * 1024), "3 GB");
    }

    #[test]
    fn sizes_round_up_into_the_next_unit() {
        assert_eq!(size(1024 * 1024 - 1), "1 MB");
        assert_eq!(size(3 * 1024 * 1024 * 1024 - 1), "3 GB");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024 * 1023), "1023 KB");
    }

    #[cfg(unix)]
    #[test]
    fn special_permission_bits_change_the_execute_marks_and_mode_digits() {
        assert_eq!(unix_permissions(0o4755, '-'), "-rwsr-xr-x · 4755");
        assert_eq!(unix_permissions(0o4644, '-'), "-rwSr--r-- · 4644");
        assert_eq!(unix_permissions(0o2750, 'd'), "drwxr-s--- · 2750");
        assert_eq!(unix_permissions(0o1777, 'd'), "drwxrwxrwt · 1777");
        assert_eq!(unix_permissions(0o1755, 'd'), "drwxr-xr-t · 1755");
        assert_eq!(unix_permissions(0o1754, 'd'), "drwxr-xr-T · 1754");
    }

    #[test]
    fn extensions_read_as_kinds() {
        assert_eq!(kind("src", true, false), "Folder");
        assert_eq!(kind("notes.md", false, false), "Markdown document");
        assert_eq!(kind("archive.weird", false, false), "WEIRD file");
        assert_eq!(kind("LICENSE", false, false), "Document");
        assert_eq!(kind("link", false, true), "Alias");
    }

    #[test]
    fn extension_matching_ignores_case() {
        assert_eq!(kind("PHOTO.PNG", false, false), "PNG image");
        assert_eq!(kind("Notes.MD", false, false), "Markdown document");
        assert_eq!(kind("archive.WEIRD", false, false), "WEIRD file");
    }
}
