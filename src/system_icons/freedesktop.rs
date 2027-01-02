//! Looking up the desktop's icon theme: which theme is current, what its pictures are called,
//! and which file of each name to hand Rune.
//!
//! The theme named by GTK or KDE is searched first, then the themes it inherits and the
//! `hicolor` fallback, each read once into an index from icon name to the best file of that
//! name. A picture is read and handed to Rune's content-addressed cache the first time a row
//! asks for it and kept, so a scroll costs nothing after the first frame. A name the theme does
//! not carry is remembered as missing, so a folder of text files does not rebuild the index on
//! every frame. A watcher on the theme's inputs clears all of that when the desktop's theme,
//! an icon file or a theme folder changes, and the next frame draws the new picture.

mod load;
mod watch;

use crate::app::Entry;
use rune::{Image, ImageCache, Waker};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use watch::Watch;

use super::IconPoll;

/// The size an icon is rasterized at: the inspector's 52 points, a little over one device
/// pixel each, which the list and the grid scale down from.
const ICON_PIXELS: f32 = 64.0;
/// Themes keep icons a few folders deep (`128x128/apps`); a deeper tree is not an icon theme.
const MAX_DEPTH: usize = 4;

pub struct SystemIcons {
    cache: Option<Arc<ImageCache>>,
    inputs: Inputs,
    themes: RefCell<Vec<Theme>>,
    scanned: Cell<bool>,
    images: RefCell<HashMap<&'static str, Option<Image>>>,
    pending: RefCell<HashMap<&'static str, load::IconLoading>>,
    arming: RefCell<Option<load::Arming>>,
    epoch: Cell<u64>,
    generation: Cell<u64>,
    enabled: bool,
    wake: Option<Waker>,
    watch: Watch,
}

impl Default for SystemIcons {
    fn default() -> SystemIcons {
        SystemIcons {
            cache: None,
            inputs: Inputs::from_env(),
            themes: RefCell::new(Vec::new()),
            scanned: Cell::new(false),
            images: RefCell::new(HashMap::new()),
            pending: RefCell::new(HashMap::new()),
            arming: RefCell::new(None),
            epoch: Cell::new(0),
            generation: Cell::new(0),
            enabled: false,
            wake: None,
            watch: Watch::default(),
        }
    }
}

impl SystemIcons {
    pub fn attach(&mut self, cache: Arc<ImageCache>) {
        self.cache = Some(cache);
    }

    /// Follows the system-icons setting: enabling watches the theme's inputs and clears
    /// whatever an earlier enable kept, while disabling drops the watcher and releases the
    /// pictures. Returns whether the setting changed, so the frame redraws the rows.
    pub fn sync(&mut self, enabled: bool, wake: Option<Waker>) -> bool {
        if let Some(wake) = wake {
            self.wake = Some(wake);
        }
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.invalidate();
        if enabled {
            self.arm();
        } else {
            self.watch.disarm();
        }
        true
    }

    /// Lands background icon and watcher work, turns the watcher's changes into a theme
    /// rebuild, or reports when the next rebuild is due so the poll can schedule it.
    pub fn poll(&mut self, now: Instant) -> IconPoll {
        let mut changed = self.land_icons();
        let poll = self.watch.poll(now);
        if poll.changed && self.enabled {
            self.invalidate();
            self.arm();
            changed = true;
        }
        let mut due = if poll.changed { None } else { poll.due };
        if self.land_arming() {
            changed = true;
            due = None;
        }
        IconPoll { changed, due }
    }

    /// The generation a row's memo includes: every invalidation advances it so rows and tiles
    /// rebuild with the theme's new pictures.
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// Forgets every theme index and picture, including remembered misses, and advances the
    /// generation. The next lookup discovers and indexes the theme afresh.
    pub fn invalidate(&self) {
        self.images.borrow_mut().clear();
        self.pending.borrow_mut().clear();
        self.arming.borrow_mut().take();
        *self.themes.borrow_mut() = Vec::new();
        self.scanned.set(false);
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    /// The theme's picture for a row, if the theme carries one.
    pub fn image(&self, entry: &Entry) -> Option<Image> {
        for &name in names(entry) {
            if let Some(image) = self.image_for(name) {
                return Some(image);
            }
        }
        None
    }

    fn image_for(&self, name: &'static str) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        if let Some(kept) = self.images.borrow().get(name) {
            return kept.clone();
        }
        if self.arming.borrow().is_some() {
            return None;
        }
        let Some(path) = self.resolve(name) else {
            self.images.borrow_mut().insert(name, None);
            return None;
        };
        if self.wake.is_some() {
            self.request_icon(name, path, cache.clone());
            return None;
        }
        let image =
            load::read_bounded(&path).map(|bytes| cache.load_scaled(bytes, ICON_PIXELS, 1.0));
        self.images.borrow_mut().insert(name, image.clone());
        image
    }

    fn resolve(&self, name: &str) -> Option<PathBuf> {
        self.themes().iter().find_map(|theme| theme.find(name))
    }

    fn themes(&self) -> std::cell::Ref<'_, Vec<Theme>> {
        if !self.scanned.get() {
            self.scanned.set(true);
            *self.themes.borrow_mut() = discover(&self.inputs);
        }
        self.themes.borrow()
    }

    #[cfg(test)]
    pub(crate) fn test_theme(&mut self, dir: PathBuf) {
        self.themes.replace(vec![Theme::at(dir)]);
        self.scanned.set(true);
    }
}

/// The paths the resolution reads from the desktop, kept together so tests can point at a
/// temporary theme instead of the process environment.
#[derive(Clone)]
struct Inputs {
    config_home: Option<PathBuf>,
    roots: Vec<PathBuf>,
}

impl Inputs {
    fn from_env() -> Inputs {
        Inputs {
            config_home: config_home(),
            roots: roots(),
        }
    }
}

/// One theme's folder, with its icons read from disk the first time it is asked for a name.
struct Theme {
    dir: PathBuf,
    icons: RefCell<Option<HashMap<String, PathBuf>>>,
}

impl Theme {
    fn at(dir: PathBuf) -> Theme {
        Theme {
            dir,
            icons: RefCell::new(None),
        }
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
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
fn discover(inputs: &Inputs) -> Vec<Theme> {
    let mut themes = Vec::new();
    for name in chain(inputs) {
        for root in &inputs.roots {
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

/// The current theme's name, then every theme it inherits, then `hicolor`. Theme names are
/// single folder names; a configured or inherited value with a path in it is ignored.
fn chain(inputs: &Inputs) -> Vec<String> {
    let mut names = Vec::new();
    let mut queue = VecDeque::new();
    let selected = theme_name(inputs);
    if valid_theme_name(&selected) {
        queue.push_back(selected);
    }
    while let Some(name) = queue.pop_front() {
        if names.contains(&name) {
            continue;
        }
        queue.extend(inherits(&name, &inputs.roots));
        names.push(name);
    }
    if !names.iter().any(|name| name == "hicolor") {
        names.push("hicolor".to_owned());
    }
    names
}

fn valid_theme_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

fn theme_name(inputs: &Inputs) -> String {
    gtk_theme(inputs.config_home.as_deref())
        .or_else(|| kde_theme(inputs.config_home.as_deref()))
        .unwrap_or_else(|| "hicolor".to_owned())
}

fn gtk_theme(config: Option<&Path>) -> Option<String> {
    let config = config?;
    for dir in ["gtk-4.0", "gtk-3.0"] {
        if let Ok(text) = std::fs::read_to_string(config.join(dir).join("settings.ini"))
            && let Some(value) = ini_value(&text, "gtk-icon-theme-name")
        {
            return Some(value);
        }
    }
    None
}

fn kde_theme(config: Option<&Path>) -> Option<String> {
    let text = std::fs::read_to_string(config?.join("kdeglobals")).ok()?;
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
fn inherits(name: &str, roots: &[PathBuf]) -> Vec<String> {
    for root in roots {
        let index = root.join(name).join("index.theme");
        let Ok(text) = std::fs::read_to_string(&index) else {
            continue;
        };
        return ini_value(&text, "Inherits")
            .unwrap_or_default()
            .split(',')
            .map(|parent| parent.trim().to_owned())
            .filter(|parent| valid_theme_name(parent))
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
    let dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    roots.extend(data_roots(&dirs));
    roots
}

/// The icon folders under a `XDG_DATA_DIRS` value: relative entries are ignored, as the XDG
/// base directory spec requires.
fn data_roots(dirs: &str) -> Vec<PathBuf> {
    dirs.split(':')
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("icons"))
        .collect()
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

/// Every picture a theme folder carries, by icon name, keeping the best one of each name.
fn index(dir: &Path) -> HashMap<String, PathBuf> {
    let mut icons = HashMap::new();
    walk(dir, dir, 0, &mut icons);
    icons
}

fn walk(root: &Path, dir: &Path, depth: usize, icons: &mut HashMap<String, PathBuf>) {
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
            walk(root, &path, depth + 1, icons);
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
            Some(kept) if rank(root, &path) <= rank(root, kept) => {}
            _ => {
                icons.insert(name, path);
            }
        }
    }
}

/// How good a file is for drawing at any size: a vector beats a raster, and among rasters the
/// one nearest 128 pixels wins, with anything under that sized down less. The size comes from
/// the theme-relative directory, never from an ancestor above the theme.
fn rank(root: &Path, path: &Path) -> (u8, u16) {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return (2, u16::MAX);
    }
    let relative = path.strip_prefix(root).unwrap_or(path);
    let size = relative
        .parent()
        .into_iter()
        .flat_map(Path::components)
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
mod tests;
