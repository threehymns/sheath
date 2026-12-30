use super::{Place, Section};
use crate::app::{home_dir, root_dir};
use crate::icons;
use rune::Icon;
use rune_kit::glyphs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
enum UserFolder {
    Desktop,
    Documents,
    Downloads,
    Pictures,
}

impl UserFolder {
    fn default_name(self) -> &'static str {
        match self {
            UserFolder::Desktop => "Desktop",
            UserFolder::Documents => "Documents",
            UserFolder::Downloads => "Downloads",
            UserFolder::Pictures => "Pictures",
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn xdg_key(self) -> &'static str {
        match self {
            UserFolder::Desktop => "XDG_DESKTOP_DIR",
            UserFolder::Documents => "XDG_DOCUMENTS_DIR",
            UserFolder::Downloads => "XDG_DOWNLOAD_DIR",
            UserFolder::Pictures => "XDG_PICTURES_DIR",
        }
    }

    #[cfg(target_os = "windows")]
    fn known_folder(self) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures,
            SHGetKnownFolderPath,
        };
        let id = match self {
            UserFolder::Desktop => &FOLDERID_Desktop,
            UserFolder::Documents => &FOLDERID_Documents,
            UserFolder::Downloads => &FOLDERID_Downloads,
            UserFolder::Pictures => &FOLDERID_Pictures,
        };
        let mut raw: *mut u16 = std::ptr::null_mut();
        let hr = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
        if hr < 0 || raw.is_null() {
            return None;
        }
        let len = unsafe { (0..).take_while(|&i| *raw.add(i) != 0).count() };
        let path = std::ffi::OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) });
        unsafe { CoTaskMemFree(raw as *const std::ffi::c_void) };
        Some(PathBuf::from(path))
    }
}

#[cfg(target_os = "windows")]
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(pv: *const std::ffi::c_void);
}

enum Anchor {
    Home,
    User(UserFolder),
    Root,
    Temp,
}

pub(super) struct Builtin {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) icon: &'static Icon,
    pub(super) section: Section,
    anchor: Anchor,
}

pub(super) const BUILTINS: [Builtin; 7] = [
    Builtin {
        id: "home",
        name: "Home",
        icon: &icons::HOUSE,
        section: Section::Favourites,
        anchor: Anchor::Home,
    },
    Builtin {
        id: "desktop",
        name: "Desktop",
        icon: &icons::DESKTOP,
        section: Section::Favourites,
        anchor: Anchor::User(UserFolder::Desktop),
    },
    Builtin {
        id: "documents",
        name: "Documents",
        icon: &icons::DOCUMENTS,
        section: Section::Favourites,
        anchor: Anchor::User(UserFolder::Documents),
    },
    Builtin {
        id: "downloads",
        name: "Downloads",
        icon: &icons::DOWNLOADS,
        section: Section::Favourites,
        anchor: Anchor::User(UserFolder::Downloads),
    },
    Builtin {
        id: "pictures",
        name: "Pictures",
        icon: &icons::PICTURES,
        section: Section::Favourites,
        anchor: Anchor::User(UserFolder::Pictures),
    },
    Builtin {
        id: "root",
        name: "Computer",
        icon: &icons::DRIVE,
        section: Section::Locations,
        anchor: Anchor::Root,
    },
    Builtin {
        id: "temp",
        name: "Temporary",
        icon: &glyphs::FOLDER,
        section: Section::Locations,
        anchor: Anchor::Temp,
    },
];

impl Builtin {
    pub(super) fn path(&self) -> Option<PathBuf> {
        self.path_with(home_dir().as_deref())
    }

    /// The builtin's folder for an already-resolved home, so resolving every builtin in
    /// one load stats the home folder once instead of once per home-anchored place.
    pub(super) fn path_with(&self, home: Option<&Path>) -> Option<PathBuf> {
        match self.anchor {
            Anchor::Home => home.map(Path::to_path_buf),
            Anchor::User(folder) => user_folder(folder, home),
            Anchor::Root => Some(root_dir()),
            // `std::env::temp_dir` panics on wasm; the web build's tree has a `/tmp` instead.
            Anchor::Temp => {
                #[cfg(target_arch = "wasm32")]
                {
                    Some(PathBuf::from("/tmp"))
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    Some(std::env::temp_dir())
                }
            }
        }
    }

    // A builtin whose folder is missing still gets its place: the sidebar filters by live
    // existence each frame, so recreating the folder while the app runs makes the row appear
    // again instead of the place being forgotten until the next launch.
    pub(super) fn place_with(&self, home: Option<&Path>) -> Option<Place> {
        Some(Place {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            icon: self.icon,
            path: self.path_with(home)?,
            hidden: false,
        })
    }
}

fn user_folder(folder: UserFolder, home: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Some(path) = folder.known_folder() {
        return Some(path);
    }
    let home = home?;
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(path) = xdg_user_dir(folder, home) {
        return Some(path);
    }
    Some(home.join(folder.default_name()))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn xdg_user_dir(folder: UserFolder, home: &Path) -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let text = std::fs::read_to_string(config_home.join("user-dirs.dirs")).ok()?;
    parse_xdg_user_dir(&text, folder.xdg_key(), home)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn parse_xdg_user_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let mut resolved = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap_or(value);
        let path = if let Some(rest) = value.strip_prefix("~/") {
            if rest.is_empty() {
                home.to_path_buf()
            } else {
                home.join(expand_xdg_value(rest, home))
            }
        } else if value == "~" {
            home.to_path_buf()
        } else {
            expand_xdg_value(value, home)
        };
        // A later assignment overrides an earlier one, as sourcing the file would, and a
        // folder disabled back to `$HOME` turns it off again.
        resolved = if !path.is_absolute() || path == home {
            None
        } else {
            Some(path)
        };
    }
    resolved
}

/// Expands `$HOME` / `${HOME}` and decodes the POSIX double-quote escapes (`\\`, `\"`, `\$`,
/// `` \` ``) in one left-to-right pass, preserving the native bytes of `home` and the value.
#[cfg(all(unix, not(target_os = "macos")))]
fn expand_xdg_value(value: &str, home: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let home_bytes = home.as_os_str().as_bytes();
    let mut out = Vec::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(escaped @ ('\\' | '"' | '$' | '`')) => {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(escaped.encode_utf8(&mut buf).as_bytes());
                }
                Some(other) => {
                    out.push(b'\\');
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                }
                None => out.push(b'\\'),
            },
            '$' => {
                let mut braced = chars.clone();
                let braced_home = braced.next() == Some('{')
                    && ['H', 'O', 'M', 'E', '}']
                        .iter()
                        .all(|&expected| braced.next() == Some(expected));
                let mut plain = chars.clone();
                let plain_home = ['H', 'O', 'M', 'E']
                    .iter()
                    .all(|&expected| plain.next() == Some(expected))
                    // `$HOMELESS` names another variable: only a whole `$HOME` (or `$HOME/...`)
                    // expands, never a longer word that happens to start with it.
                    && plain.next().is_none_or(|next| next == '/');
                let home_ref = if braced_home {
                    Some(6)
                } else if plain_home {
                    Some(4)
                } else {
                    None
                };
                if let Some(count) = home_ref {
                    for _ in 0..count {
                        chars.next();
                    }
                    out.extend_from_slice(home_bytes);
                } else {
                    out.push(b'$');
                }
            }
            _ => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

pub(super) fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.id == id)
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn xdg_user_dirs_override_the_english_defaults() {
        let home = Path::new("/home/me");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"/mnt/data/Téléchargements\"\n";
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DESKTOP_DIR", home),
            Some(PathBuf::from("/home/me/Bureau"))
        );
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DOWNLOAD_DIR", home),
            Some(PathBuf::from("/mnt/data/Téléchargements"))
        );
        assert_eq!(parse_xdg_user_dir(text, "XDG_PICTURES_DIR", home), None);
    }

    #[test]
    fn a_disabled_xdg_folder_falls_back_to_the_english_name() {
        let home = Path::new("/home/me");
        assert_eq!(
            parse_xdg_user_dir("XDG_DESKTOP_DIR=\"$HOME\"\n", "XDG_DESKTOP_DIR", home),
            None
        );
    }

    #[test]
    fn xdg_user_dirs_decode_quoted_escapes_and_keep_escaped_home_literal() {
        let home = Path::new("/home/me");
        let text = concat!(
            "XDG_DOWNLOAD_DIR=\"$HOME/Reports\\\"2026\"\n",
            "XDG_DESKTOP_DIR=\"$HOME/\\$HOME\"\n",
            "XDG_PICTURES_DIR=\"$HOME/a\\\\b\\`c\"\n",
        );
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DOWNLOAD_DIR", home),
            Some(PathBuf::from("/home/me/Reports\"2026"))
        );
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DESKTOP_DIR", home),
            Some(PathBuf::from("/home/me/$HOME"))
        );
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_PICTURES_DIR", home),
            Some(PathBuf::from("/home/me/a\\b`c"))
        );
    }

    #[test]
    fn xdg_user_dirs_last_assignment_wins() {
        let home = Path::new("/home/me");
        let text = "XDG_DOWNLOAD_DIR=\"$HOME/First\"\n\
                    XDG_DOWNLOAD_DIR=\"$HOME/Second\"\n\
                    XDG_DESKTOP_DIR=\"$HOME/Desk\"\n\
                    XDG_DESKTOP_DIR=\"$HOME\"\n";
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DOWNLOAD_DIR", home),
            Some(PathBuf::from("/home/me/Second"))
        );
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DESKTOP_DIR", home),
            None,
            "a later disabled assignment turns the folder off"
        );
    }

    #[test]
    fn xdg_user_dirs_only_expand_a_whole_home_variable() {
        let home = Path::new("/home/me");
        assert_eq!(
            expand_xdg_value("$HOME/Downloads", home),
            PathBuf::from("/home/me/Downloads")
        );
        assert_eq!(
            expand_xdg_value("${HOME}/Downloads", home),
            PathBuf::from("/home/me/Downloads")
        );
        assert_eq!(
            expand_xdg_value("$HOMELESS/x", home),
            PathBuf::from("$HOMELESS/x"),
            "a longer variable name is not $HOME plus a suffix"
        );
    }

    #[test]
    fn xdg_user_dirs_preserve_non_utf8_home_bytes() {
        use std::ffi::OsString;
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let home = PathBuf::from(OsString::from_vec(vec![b'/', b'h', b'o', 0xff, b'm', b'e']));
        let text = "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DESKTOP_DIR=\"~/Desktop\"\n";
        let downloads = parse_xdg_user_dir(text, "XDG_DOWNLOAD_DIR", &home).unwrap();
        assert_eq!(downloads.as_os_str().as_bytes(), b"/ho\xffme/Downloads");
        let desktop = parse_xdg_user_dir(text, "XDG_DESKTOP_DIR", &home).unwrap();
        assert_eq!(desktop.as_os_str().as_bytes(), b"/ho\xffme/Desktop");
    }
}
