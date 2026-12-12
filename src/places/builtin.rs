use super::{Place, Section};
use crate::app::{home_dir, root_dir};
use crate::icons;
use rune::Icon;
use rune_kit::glyphs;
use std::path::{Path, PathBuf};

enum Anchor {
    Home,
    UnderHome(&'static str),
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
        anchor: Anchor::UnderHome("Desktop"),
    },
    Builtin {
        id: "documents",
        name: "Documents",
        icon: &icons::DOCUMENTS,
        section: Section::Favourites,
        anchor: Anchor::UnderHome("Documents"),
    },
    Builtin {
        id: "downloads",
        name: "Downloads",
        icon: &icons::DOWNLOADS,
        section: Section::Favourites,
        anchor: Anchor::UnderHome("Downloads"),
    },
    Builtin {
        id: "pictures",
        name: "Pictures",
        icon: &icons::PICTURES,
        section: Section::Favourites,
        anchor: Anchor::UnderHome("Pictures"),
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
            Anchor::UnderHome(folder) => home.map(|home| home.join(folder)),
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
    pub(super) fn place(&self) -> Option<Place> {
        self.place_with(home_dir().as_deref())
    }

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

pub(super) fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.id == id)
}
