//! The extensions a MIME type stands for.
//!
//! A FileChooser filter names content types, while the picker matches names, so each type is
//! widened to the extensions its files actually have. A type the table does not know adds no
//! glob, and a filter with no globs at all shows every file rather than hiding the one the app
//! asked for. The table is deliberately concrete: `text/*` covers the text formats a picker is
//! asked for, not every subtype in existence, because an over-wide filter hides choices.

/// The globs a MIME type stands for, for the types a file picker is asked for in practice. A
/// parameter (`; charset=…`) is ignored, and a subtype wildcard covers the common formats of its
/// family, as the portal allows.
pub fn mime_globs(mime: &str) -> &'static [&'static str] {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        // Documents and text.
        "text/plain" => &["*.txt", "*.text"],
        "text/markdown" | "text/x-markdown" => &["*.md", "*.markdown"],
        "text/html" => &["*.html", "*.htm"],
        // XHTML is HTML that may also be written as `.xhtml` or `.xht`. The HTML names stay
        // first: a Save adds the first glob's extension, and that stays `.html`.
        "application/xhtml+xml" => &["*.html", "*.htm", "*.xhtml", "*.xht"],
        "text/css" => &["*.css"],
        "text/csv" => &["*.csv"],
        "application/xml" | "text/xml" => &["*.xml"],
        "application/json" => &["*.json"],
        // A linked-data document is JSON, but a `.jsonld` file is not a plain `.json` one: the
        // type matches both, while a plain `application/json` request stays `.json` only. The
        // `.json` name stays first so a Save keeps adding `.json`.
        "application/ld+json" => &["*.json", "*.jsonld"],
        "application/yaml" | "application/x-yaml" | "text/yaml" => &["*.yaml", "*.yml"],
        "application/toml" | "text/x-toml" => &["*.toml"],
        "text/calendar" => &["*.ics"],
        "text/vcard" | "text/x-vcard" => &["*.vcf"],
        "application/pdf" => &["*.pdf"],
        "application/rtf" | "text/rtf" => &["*.rtf"],
        "application/epub+zip" => &["*.epub"],
        "text/x-tex" | "application/x-tex" => &["*.tex"],
        "application/x-desktop" => &["*.desktop"],
        // Code a frontend may ask for by its language type.
        "application/javascript" | "application/x-javascript" | "text/javascript" => {
            &["*.js", "*.mjs", "*.cjs"]
        }
        "application/typescript" | "text/x-typescript" => &["*.ts", "*.tsx"],
        "text/x-python" | "application/x-python" => &["*.py"],
        "application/x-python-code" => &["*.pyc", "*.pyo"],
        "application/x-shellscript" | "application/x-sh" | "text/x-shellscript" => &["*.sh"],
        "text/x-csrc" => &["*.c"],
        "text/x-chdr" => &["*.h"],
        "text/x-c++src" => &["*.cc", "*.cpp", "*.cxx"],
        "text/x-c++hdr" => &["*.hh", "*.hpp", "*.hxx"],
        "text/x-java" | "text/x-java-source" => &["*.java"],
        "text/x-rust" => &["*.rs"],
        "text/x-go" => &["*.go"],
        "text/x-ruby" => &["*.rb"],
        "text/x-perl" => &["*.pl", "*.pm"],
        "text/x-php" | "application/x-httpd-php" => &["*.php"],
        "text/x-lua" => &["*.lua"],
        "text/x-haskell" => &["*.hs"],
        // Archives, packages and disk images.
        "application/zip" | "application/x-zip" | "application/x-zip-compressed" => &["*.zip"],
        "application/x-tar" => &["*.tar"],
        "application/gzip" | "application/x-gzip" => &["*.gz", "*.tgz"],
        "application/x-compressed-tar" => &["*.tar.gz", "*.tgz"],
        "application/x-7z-compressed" => &["*.7z"],
        "application/vnd.rar" | "application/x-rar-compressed" => &["*.rar"],
        "application/x-bzip2" => &["*.bz2"],
        "application/x-xz" => &["*.xz"],
        "application/zstd" | "application/x-zstd" => &["*.zst"],
        "application/x-lz4" => &["*.lz4"],
        "application/x-lzma" => &["*.lzma"],
        "application/x-iso9660-image" => &["*.iso"],
        "application/x-apple-diskimage" => &["*.dmg"],
        "application/vnd.debian.binary-package" => &["*.deb"],
        "application/x-rpm" => &["*.rpm"],
        "application/x-msdownload" => &["*.exe", "*.dll"],
        "application/x-bittorrent" => &["*.torrent"],
        "application/x-mobipocket-ebook" | "application/vnd.amazon.ebook" => &["*.mobi", "*.azw"],
        // Office documents.
        "application/msword" => &["*.doc"],
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => &["*.docx"],
        "application/vnd.ms-excel" => &["*.xls"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => &["*.xlsx"],
        "application/vnd.ms-powerpoint" => &["*.ppt"],
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => &["*.pptx"],
        "application/vnd.oasis.opendocument.text" => &["*.odt"],
        "application/vnd.oasis.opendocument.spreadsheet" => &["*.ods"],
        "application/vnd.oasis.opendocument.presentation" => &["*.odp"],
        // Pictures, sound and video.
        "image/png" => &["*.png"],
        "image/jpeg" | "image/jpg" | "image/pjpeg" => &["*.jpg", "*.jpeg"],
        "image/gif" => &["*.gif"],
        "image/webp" => &["*.webp"],
        "image/svg+xml" => &["*.svg"],
        "image/bmp" => &["*.bmp"],
        "image/tiff" => &["*.tif", "*.tiff"],
        "image/avif" => &["*.avif"],
        "image/heic" => &["*.heic"],
        "image/x-icon" | "image/vnd.microsoft.icon" => &["*.ico"],
        "image/x-xcf" => &["*.xcf"],
        "image/vnd.adobe.photoshop" => &["*.psd"],
        "audio/mpeg" | "audio/mp3" | "audio/x-mpeg" => &["*.mp3"],
        "audio/wav" | "audio/x-wav" => &["*.wav"],
        "audio/flac" | "audio/x-flac" => &["*.flac"],
        "audio/ogg" | "application/ogg" => &["*.ogg", "*.oga"],
        "audio/mp4" | "audio/x-m4a" => &["*.m4a"],
        "audio/aac" => &["*.aac"],
        "audio/opus" => &["*.opus"],
        "video/mp4" => &["*.mp4"],
        "video/webm" => &["*.webm"],
        "video/x-matroska" => &["*.mkv"],
        "video/quicktime" => &["*.mov"],
        "video/x-msvideo" => &["*.avi"],
        "video/mpeg" => &["*.mpeg", "*.mpg"],
        "video/x-ms-wmv" => &["*.wmv"],
        "video/ogg" => &["*.ogv"],
        "video/x-flv" => &["*.flv"],
        // Fonts.
        "font/ttf" | "application/x-font-ttf" => &["*.ttf"],
        "font/otf" | "application/x-font-otf" => &["*.otf"],
        "font/woff" | "application/font-woff" => &["*.woff"],
        "font/woff2" => &["*.woff2"],
        "font/*" => &["*.ttf", "*.otf", "*.woff", "*.woff2"],
        "text/*" => &[
            "*.txt",
            "*.text",
            "*.md",
            "*.markdown",
            "*.csv",
            "*.html",
            "*.htm",
            "*.json",
            "*.xml",
            "*.yaml",
            "*.yml",
            "*.toml",
            "*.ics",
            "*.vcf",
            "*.css",
            "*.rtf",
        ],
        "image/*" => &[
            "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.svg", "*.bmp", "*.tif", "*.tiff",
            "*.avif", "*.heic", "*.ico", "*.xcf", "*.psd",
        ],
        "audio/*" => &[
            "*.mp3", "*.wav", "*.flac", "*.ogg", "*.oga", "*.m4a", "*.aac", "*.opus",
        ],
        "video/*" => &[
            "*.mp4", "*.webm", "*.mkv", "*.mov", "*.avi", "*.mpeg", "*.mpg", "*.wmv", "*.ogv",
        ],
        _ => &[],
    }
}
