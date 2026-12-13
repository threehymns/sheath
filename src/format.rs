use std::borrow::Cow;
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Local};

pub fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let n = bytes as f64;
    let (value, unit) = if bytes < 1024 {
        return format!("{bytes} B");
    } else if n < KB * KB {
        (n / KB, "KB")
    } else if n < KB * KB * KB {
        (n / (KB * KB), "MB")
    } else if n < KB * KB * KB * KB {
        (n / (KB * KB * KB), "GB")
    } else {
        (n / (KB * KB * KB * KB), "TB")
    };
    let text = format!("{value:.1}");
    let text = text.trim_end_matches(".0");
    format!("{text} {unit}")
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

pub fn kind_cow(name: &str, is_dir: bool, is_symlink: bool) -> Cow<'static, str> {
    if is_dir {
        return Cow::Borrowed(if is_symlink { "Folder alias" } else { "Folder" });
    }
    if is_symlink {
        return Cow::Borrowed("Alias");
    }
    let Some(ext) = Path::new(name).extension() else {
        return Cow::Borrowed("Document");
    };
    if ext.is_empty() {
        return Cow::Borrowed("Document");
    }
    if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") {
        Cow::Borrowed("Markdown document")
    } else if ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("log") {
        Cow::Borrowed("Text document")
    } else if ext.eq_ignore_ascii_case("rs") {
        Cow::Borrowed("Rust source")
    } else if ext.eq_ignore_ascii_case("ts") || ext.eq_ignore_ascii_case("tsx") {
        Cow::Borrowed("TypeScript source")
    } else if ext.eq_ignore_ascii_case("js")
        || ext.eq_ignore_ascii_case("jsx")
        || ext.eq_ignore_ascii_case("mjs")
        || ext.eq_ignore_ascii_case("cjs")
    {
        Cow::Borrowed("JavaScript source")
    } else if ext.eq_ignore_ascii_case("py") {
        Cow::Borrowed("Python source")
    } else if ext.eq_ignore_ascii_case("go") {
        Cow::Borrowed("Go source")
    } else if ext.eq_ignore_ascii_case("swift") {
        Cow::Borrowed("Swift source")
    } else if ext.eq_ignore_ascii_case("c") || ext.eq_ignore_ascii_case("h") {
        Cow::Borrowed("C source")
    } else if ext.eq_ignore_ascii_case("cc")
        || ext.eq_ignore_ascii_case("cpp")
        || ext.eq_ignore_ascii_case("hpp")
    {
        Cow::Borrowed("C++ source")
    } else if ext.eq_ignore_ascii_case("json") {
        Cow::Borrowed("JSON file")
    } else if ext.eq_ignore_ascii_case("toml") {
        Cow::Borrowed("TOML file")
    } else if ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml") {
        Cow::Borrowed("YAML file")
    } else if ext.eq_ignore_ascii_case("png") {
        Cow::Borrowed("PNG image")
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        Cow::Borrowed("JPEG image")
    } else if ext.eq_ignore_ascii_case("gif") {
        Cow::Borrowed("GIF image")
    } else if ext.eq_ignore_ascii_case("webp") {
        Cow::Borrowed("WebP image")
    } else if ext.eq_ignore_ascii_case("bmp") {
        Cow::Borrowed("BMP image")
    } else if ext.eq_ignore_ascii_case("avif") {
        Cow::Borrowed("AVIF image")
    } else if ext.eq_ignore_ascii_case("heic") || ext.eq_ignore_ascii_case("heif") {
        Cow::Borrowed("HEIC image")
    } else if ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff") {
        Cow::Borrowed("TIFF image")
    } else if ext.eq_ignore_ascii_case("ico") {
        Cow::Borrowed("Icon")
    } else if ext.eq_ignore_ascii_case("svg") {
        Cow::Borrowed("SVG image")
    } else if ext.eq_ignore_ascii_case("pdf") {
        Cow::Borrowed("PDF document")
    } else if ext.eq_ignore_ascii_case("zip") {
        Cow::Borrowed("ZIP archive")
    } else if ext.eq_ignore_ascii_case("apk") {
        Cow::Borrowed("Android package")
    } else if ext.eq_ignore_ascii_case("tar") {
        Cow::Borrowed("Tar archive")
    } else if ext.eq_ignore_ascii_case("tgz")
        || ext.eq_ignore_ascii_case("gz")
        || ext.eq_ignore_ascii_case("xz")
        || ext.eq_ignore_ascii_case("zst")
    {
        Cow::Borrowed("Archive")
    } else if ext.eq_ignore_ascii_case("mp3")
        || ext.eq_ignore_ascii_case("wav")
        || ext.eq_ignore_ascii_case("flac")
        || ext.eq_ignore_ascii_case("ogg")
    {
        Cow::Borrowed("Audio")
    } else if ext.eq_ignore_ascii_case("mp4")
        || ext.eq_ignore_ascii_case("mov")
        || ext.eq_ignore_ascii_case("mkv")
        || ext.eq_ignore_ascii_case("webm")
    {
        Cow::Borrowed("Video")
    } else if ext.eq_ignore_ascii_case("sh")
        || ext.eq_ignore_ascii_case("bash")
        || ext.eq_ignore_ascii_case("zsh")
        || ext.eq_ignore_ascii_case("fish")
    {
        Cow::Borrowed("Shell script")
    } else if ext.eq_ignore_ascii_case("css") || ext.eq_ignore_ascii_case("scss") {
        Cow::Borrowed("Stylesheet")
    } else if ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm") {
        Cow::Borrowed("HTML document")
    } else {
        Cow::Owned(format!(
            "{} file",
            ext.to_string_lossy().to_ascii_uppercase()
        ))
    }
}

#[cfg(test)]
pub fn kind(name: &str, is_dir: bool, is_symlink: bool) -> String {
    kind_cow(name, is_dir, is_symlink).into_owned()
}

pub fn permissions_from(
    mode: Option<u32>,
    is_dir: bool,
    meta_symlink: bool,
    readonly: bool,
) -> String {
    let Some(mode) = mode else {
        return if readonly {
            "Read-only".into()
        } else {
            "Read & write".into()
        };
    };
    let mut out = String::with_capacity(10);
    out.push(if is_dir {
        'd'
    } else if meta_symlink {
        'l'
    } else {
        '-'
    });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        out.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        out.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }
    format!("{out} · {:03o}", mode & 0o777)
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
    fn extensions_read_as_kinds() {
        assert_eq!(kind("src", true, false), "Folder");
        assert_eq!(kind("notes.md", false, false), "Markdown document");
        assert_eq!(kind("archive.weird", false, false), "WEIRD file");
        assert_eq!(kind("LICENSE", false, false), "Document");
        assert_eq!(kind("link", false, true), "Alias");
    }

    #[test]
    fn known_kinds_borrow_and_unknown_kinds_own() {
        assert!(matches!(
            kind_cow("notes.TXT", false, false),
            std::borrow::Cow::Borrowed("Text document")
        ));
        assert!(matches!(
            kind_cow("archive.weird", false, false),
            std::borrow::Cow::Owned(ref text) if text == "WEIRD file"
        ));
        assert_eq!(kind("NOTES.MD", false, false), "Markdown document");
    }

    #[test]
    fn permissions_read_from_the_raw_mode() {
        assert_eq!(
            permissions_from(Some(0o644), false, false, false),
            "-rw-r--r-- · 644"
        );
        assert_eq!(
            permissions_from(Some(0o755), true, false, false),
            "drwxr-xr-x · 755"
        );
        assert_eq!(
            permissions_from(Some(0o777), false, true, false),
            "lrwxrwxrwx · 777"
        );
        assert_eq!(permissions_from(None, false, false, true), "Read-only");
        assert_eq!(permissions_from(None, false, false, false), "Read & write");
    }
}
