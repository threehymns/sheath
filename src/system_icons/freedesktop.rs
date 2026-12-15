//! Looking up the desktop's icon theme: which theme is current, what its pictures are called,
//! and which file of each name to hand Rune.
//!
//! The theme named by GTK or KDE is searched first, then the themes it inherits and the
//! `hicolor` fallback. Each theme's `index.theme` list of folders is read once, and a name is
//! looked up by probing `<folder>/<name>.svg` and `.png` there, keeping the best file by
//! `rank`; a name no listed folder carries falls back to a whole-tree index, built once, so
//! themes with no list (like `/usr/share/pixmaps`) behave as they always have. A picture is
//! handed to Rune's cache the first time a row asks for it and kept, so a scroll costs nothing
//! after the first frame. A name the themes do not carry is remembered as missing, so a folder
//! of text files does not re-probe the themes on every frame.

use crate::app::Entry;
use rune::{Image, ImageCache};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The size an icon is rasterized at: the inspector's 52 points, a little over one device
/// pixel each, which the list and the grid scale down from.
const ICON_PIXELS: f32 = 64.0;
/// Themes keep icons a few folders deep (`128x128/apps`); a deeper tree is not an icon theme.
const MAX_DEPTH: usize = 4;

#[derive(Default)]
pub struct SystemIcons {
    cache: Option<Arc<ImageCache>>,
    themes: RefCell<Vec<Theme>>,
    scanned: Cell<bool>,
    images: RefCell<HashMap<&'static str, Option<Image>>>,
}

impl SystemIcons {
    pub fn attach(&mut self, cache: Arc<ImageCache>) {
        self.cache = Some(cache);
    }

    /// The theme's picture for a row, if the theme carries one.
    pub fn image(&self, entry: &Entry) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        for &name in names(entry) {
            if let Some(kept) = self.images.borrow().get(name) {
                if kept.is_some() {
                    return kept.clone();
                }
                continue;
            }
            let image = self
                .resolve(name)
                .map(|path| cache.file(&path, ICON_PIXELS, 1.0));
            let found = image.is_some();
            self.images.borrow_mut().insert(name, image.clone());
            if found {
                return image;
            }
        }
        None
    }

    fn resolve(&self, name: &str) -> Option<PathBuf> {
        self.themes().iter().find_map(|theme| theme.find(name))
    }

    fn themes(&self) -> std::cell::Ref<'_, Vec<Theme>> {
        if !self.scanned.get() {
            self.scanned.set(true);
            *self.themes.borrow_mut() = discover();
        }
        self.themes.borrow()
    }
}

/// One theme's folder: the subfolders its `index.theme` lists, read the first time it is
/// asked for a name, and the whole-tree index built only if a name is not among them.
struct Theme {
    dir: PathBuf,
    listed: RefCell<Option<Vec<PathBuf>>>,
    icons: RefCell<Option<HashMap<String, PathBuf>>>,
}

impl Theme {
    fn at(dir: PathBuf) -> Theme {
        Theme {
            dir,
            listed: RefCell::new(None),
            icons: RefCell::new(None),
        }
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        self.probe(name).or_else(|| self.indexed(name))
    }

    /// `<folder>/<name>.svg` and `.png` in every listed folder, keeping the best by `rank`;
    /// equal ranks keep the earliest listed folder.
    fn probe(&self, name: &str) -> Option<PathBuf> {
        let mut listed = self.listed.borrow_mut();
        let listed = listed.get_or_insert_with(|| listed_directories(&self.dir));
        let mut best: Option<((u8, u16), PathBuf)> = None;
        for dir in listed.iter() {
            for ext in ["svg", "png"] {
                let candidate = dir.join(format!("{name}.{ext}"));
                if !candidate.is_file() {
                    continue;
                }
                let ranked = rank(&candidate);
                if best.as_ref().is_none_or(|(kept, _)| ranked > *kept) {
                    best = Some((ranked, candidate));
                }
            }
        }
        best.map(|(_, path)| path)
    }

    /// The whole-tree index, for a name the listed folders did not carry.
    fn indexed(&self, name: &str) -> Option<PathBuf> {
        let mut icons = self.icons.borrow_mut();
        icons
            .get_or_insert_with(|| index(&self.dir))
            .get(name)
            .cloned()
    }
}

/// The icon names a row asks for, most specific first.
fn names(entry: &Entry) -> &'static [&'static str] {
    if entry.is_dir {
        return &["folder"];
    }
    let extension = entry
        .path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "avif" | "heic"
        | "heif" | "ico" | "svg" => &["image-x-generic"],
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "mpg" | "mpeg" => &["video-x-generic"],
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "aac" | "opus" => &["audio-x-generic"],
        "pdf" => &["application-pdf", "x-office-document", "text-x-generic"],
        "doc" | "docx" | "odt" | "rtf" | "pages" => &["x-office-document", "text-x-generic"],
        "xls" | "xlsx" | "ods" | "csv" => &["x-office-spreadsheet", "text-x-generic"],
        "ppt" | "pptx" | "odp" | "key" => &["x-office-presentation", "text-x-generic"],
        "zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "tgz" => {
            &["package-x-generic"]
        }
        "rs" | "go" | "c" | "h" | "cpp" | "hpp" | "java" | "py" | "rb" | "lua" | "js" | "ts"
        | "tsx" | "jsx" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "json" => {
            &["text-x-script", "text-x-generic"]
        }
        _ => &["text-x-generic"],
    }
}

/// The theme folders to search, in order: the current theme, what it inherits, then `hicolor`.
fn discover() -> Vec<Theme> {
    let roots = roots();
    let mut themes = Vec::new();
    for name in chain() {
        for root in &roots {
            let dir = root.join(&name);
            if dir.is_dir() {
                themes.push(Theme::at(dir));
            }
        }
    }
    // Themes older than the icon theme spec still drop flat pictures here.
    let pixmaps = PathBuf::from("/usr/share/pixmaps");
    if pixmaps.is_dir() {
        themes.push(Theme::at(pixmaps));
    }
    themes
}

/// The current theme's name, then every theme it inherits, then `hicolor`.
fn chain() -> Vec<String> {
    let mut names = Vec::new();
    let mut queue = VecDeque::from([theme_name()]);
    while let Some(name) = queue.pop_front() {
        if names.contains(&name) {
            continue;
        }
        queue.extend(inherits(&name));
        names.push(name);
    }
    if !names.iter().any(|name| name == "hicolor") {
        names.push("hicolor".to_owned());
    }
    names
}

fn theme_name() -> String {
    gtk_theme()
        .or_else(kde_theme)
        .unwrap_or_else(|| "hicolor".to_owned())
}

fn gtk_theme() -> Option<String> {
    let config = config_home()?;
    for dir in ["gtk-4.0", "gtk-3.0"] {
        if let Ok(text) = std::fs::read_to_string(config.join(dir).join("settings.ini"))
            && let Some(value) = ini_value(&text, "gtk-icon-theme-name")
        {
            return Some(value);
        }
    }
    None
}

fn kde_theme() -> Option<String> {
    let text = std::fs::read_to_string(config_home()?.join("kdeglobals")).ok()?;
    let mut in_icons = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_icons = line == "[Icons]";
            continue;
        }
        if in_icons && let Some(value) = pair(line, "Theme") {
            return Some(value);
        }
    }
    None
}

/// The themes a theme's `index.theme` names as its parents.
fn inherits(name: &str) -> Vec<String> {
    for root in roots() {
        let index = root.join(name).join("index.theme");
        let Ok(text) = std::fs::read_to_string(&index) else {
            continue;
        };
        return ini_value(&text, "Inherits")
            .unwrap_or_default()
            .split(',')
            .map(|parent| parent.trim().to_owned())
            .filter(|parent| !parent.is_empty())
            .collect();
    }
    Vec::new()
}

fn roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    match std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        Some(data) => roots.push(data.join("icons")),
        None => {
            if let Some(home) = home() {
                roots.push(home.join(".local/share/icons"));
            }
        }
    }
    if let Some(home) = home() {
        roots.push(home.join(".icons"));
    }
    let dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    for dir in dirs.split(':').filter(|dir| !dir.is_empty()) {
        roots.push(PathBuf::from(dir).join("icons"));
    }
    roots
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home().map(|home| home.join(".config")))
}

/// One `key=value` line, without its quotes and surrounding space.
fn pair(line: &str, key: &str) -> Option<String> {
    let (found, value) = line.split_once('=')?;
    if found.trim() != key {
        return None;
    }
    let value = value.trim().trim_matches('"').to_owned();
    (!value.is_empty()).then_some(value)
}

fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| pair(line, key))
}

/// The subfolders a theme's `index.theme` lists in `Directories=` and
/// `ScaledDirectories=` (the scaled sizes the spec lists beside them), as paths under the
/// theme in list order. Entries that are empty, absolute, or escape the theme are skipped,
/// as are those deeper than the walk ever went and folders under a symlinked component,
/// which the walk does not recurse into either.
fn listed_directories(dir: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(dir.join("index.theme")) else {
        return Vec::new();
    };
    ["Directories", "ScaledDirectories"]
        .into_iter()
        .flat_map(|key| ini_value(&text, key).into_iter())
        .flat_map(|value| value.split(',').map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let relative = Path::new(entry);
            let mut depth = 0;
            for part in relative.components() {
                match part {
                    Component::Normal(_) => depth += 1,
                    Component::CurDir => {}
                    _ => return None,
                }
            }
            if depth > MAX_DEPTH {
                return None;
            }
            // Every component, not only the last: `lstat` on the whole path never sees
            // a symlinked parent, and probing through one reaches outside the theme.
            let mut walked = dir.to_path_buf();
            for part in relative.components() {
                if let Component::Normal(part) = part {
                    walked.push(part);
                    if walked
                        .symlink_metadata()
                        .is_ok_and(|meta| meta.file_type().is_symlink())
                    {
                        return None;
                    }
                }
            }
            Some(dir.join(relative))
        })
        .collect()
}

/// Every picture a theme folder carries, by icon name, keeping the best one of each name.
/// Built only for a name the listed folders did not carry; see `Theme::probe`.
fn index(dir: &Path) -> HashMap<String, PathBuf> {
    let mut icons = HashMap::new();
    walk(dir, 0, &mut icons);
    icons
}

fn walk(dir: &Path, depth: usize, icons: &mut HashMap<String, PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(&path, depth + 1, icons);
            continue;
        }
        let supported = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg") || ext.eq_ignore_ascii_case("png"));
        if !supported {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        match icons.get(&name) {
            Some(kept) if rank(&path) <= rank(kept) => {}
            _ => {
                icons.insert(name, path);
            }
        }
    }
}

/// How good a file is for drawing at any size: a vector beats a raster, and among rasters the
/// one nearest 128 pixels wins, with anything under that sized down less.
fn rank(path: &Path) -> (u8, u16) {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return (2, u16::MAX);
    }
    let size = path
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .find_map(|part| part.split('x').next()?.parse::<u16>().ok())
        .unwrap_or(0);
    let score = if size >= 128 {
        1000u16.saturating_sub((size - 128).min(900))
    } else {
        size
    };
    (1, score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_keeps_the_best_picture_for_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("Theme");
        for sub in [
            "16x16/apps",
            "128x128/apps",
            "512x512/apps",
            "scalable/apps",
        ] {
            std::fs::create_dir_all(theme.join(sub)).unwrap();
        }
        let small = theme.join("16x16/apps/folder.png");
        let near = theme.join("128x128/apps/folder.png");
        let large = theme.join("512x512/apps/folder.png");
        for path in [&small, &near, &large] {
            std::fs::write(path, b"").unwrap();
        }

        let theme = Theme::at(theme);
        assert_eq!(theme.find("folder"), Some(near), "128 wins over 16 and 512");

        let vector = dir.path().join("Theme/scalable/apps/folder.svg");
        std::fs::write(&vector, b"").unwrap();
        let theme = Theme::at(dir.path().join("Theme"));
        assert_eq!(
            theme.find("folder"),
            Some(vector),
            "a vector draws at any size, so it beats the raster"
        );
    }

    #[test]
    fn a_listed_theme_keeps_the_best_picture_for_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Theme");
        for sub in ["16x16/apps", "128x128/apps", "scalable/apps"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let small = root.join("16x16/apps/folder.png");
        let near = root.join("128x128/apps/folder.png");
        for path in [&small, &near] {
            std::fs::write(path, b"").unwrap();
        }
        std::fs::write(
            root.join("index.theme"),
            "[Icon Theme]\nDirectories=16x16/apps,128x128/apps,scalable/apps\n",
        )
        .unwrap();

        let theme = Theme::at(root.clone());
        assert_eq!(
            theme.find("folder"),
            Some(near),
            "128 wins over 16, list order aside"
        );

        let vector = root.join("scalable/apps/folder.svg");
        std::fs::write(&vector, b"").unwrap();
        let theme = Theme::at(root);
        assert_eq!(
            theme.find("folder"),
            Some(vector),
            "a vector beats the rasters, list order aside"
        );
    }

    #[test]
    fn a_name_outside_the_listed_folders_falls_back_to_the_walk() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("Theme");
        for sub in ["16x16/apps", "128x128/apps"] {
            std::fs::create_dir_all(theme.join(sub)).unwrap();
        }
        std::fs::write(theme.join("16x16/apps/other.png"), b"").unwrap();
        let folder = theme.join("128x128/apps/folder.png");
        std::fs::write(&folder, b"").unwrap();
        std::fs::write(
            theme.join("index.theme"),
            "[Icon Theme]\nDirectories=16x16/apps\n",
        )
        .unwrap();

        let theme = Theme::at(theme);
        assert_eq!(
            theme.find("folder"),
            Some(folder),
            "the walk still finds a picture the list does not name"
        );
    }

    // The first lookup in a fresh theme, against a theme carrying ~6,000 pictures over its
    // size/context folders: what the first folder row pays before any picture is cached.
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_first_find_in_large_theme() {
        use std::hint::black_box;
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let theme_dir = dir.path().join("Theme");
        let sizes = [
            "16x16", "24x24", "32x32", "48x48", "64x64", "128x128", "256x256", "512x512",
            "scalable",
        ];
        let contexts = [
            "actions",
            "apps",
            "categories",
            "devices",
            "emblems",
            "mimetypes",
            "places",
            "status",
        ];
        let mut directories = Vec::new();
        for size in sizes {
            for context in contexts {
                let sub = format!("{size}/{context}");
                std::fs::create_dir_all(theme_dir.join(&sub)).unwrap();
                directories.push(sub);
            }
        }
        for sub in &directories {
            for i in 0..84 {
                let ext = if i % 2 == 0 { "png" } else { "svg" };
                std::fs::write(theme_dir.join(sub).join(format!("icon-{i:04}.{ext}")), b"")
                    .unwrap();
            }
        }
        let vector = theme_dir.join("scalable/apps/folder.svg");
        std::fs::write(&vector, b"").unwrap();
        std::fs::write(theme_dir.join("128x128/apps/folder.png"), b"").unwrap();
        std::fs::write(
            theme_dir.join("index.theme"),
            format!(
                "[Icon Theme]\nName=Theme\nDirectories={}\n",
                directories.join(",")
            ),
        )
        .unwrap();
        for _ in 0..3 {
            assert_eq!(
                black_box(Theme::at(theme_dir.clone()).find("folder")),
                Some(vector.clone()),
                "the scalable vector is the folder picture the timing relies on"
            );
        }
        let mut samples = Vec::with_capacity(21);
        for _ in 0..21 {
            let at = Instant::now();
            let found = Theme::at(theme_dir.clone()).find("folder");
            samples.push(at.elapsed().as_secs_f64() * 1e3);
            assert_eq!(black_box(found), Some(vector.clone()));
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        eprintln!(
            "perf_first_find_in_large_theme first find(\"folder\") over {} pictures: \
             median {median:.3} ms",
            directories.len() * 84 + 2
        );
    }
}
