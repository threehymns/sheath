//! The window's backdrop material: Mica or Acrylic on Windows, the system's own vibrancy
//! (through Rune's system materials) on macOS, and the compositor's behind-window blur on
//! Wayland.
//!
//! The desktop draws a material *behind* the window, so the window is created transparent on
//! the platforms that have one (see `configure`), and the shell's background is a translucent
//! tint while a material is on. The tint is the kit's `bg_deep`, which paints the sidebar and
//! the frame around the content card; the card itself stays solid, so text keeps its contrast.
//!
//! Windows and Wayland go through Rune's whole-window backdrop (`WindowBackdrop`): Rune asks
//! DWM for the backdrop, or the compositor for blur (`ext_background_effect_manager_v1`, with
//! `org_kde_kwin_blur_manager` behind it on older Plasma), on the connection that owns the
//! surface, and reports through `Cx::window_backdrop` whether the desktop actually drew it.
//! macOS has no whole-window backdrop in Rune, so there the material is an element under the
//! content instead (see `backdrop`). Everywhere else there is no material to draw, the
//! setting is not offered, and a value written into `config.kdl` by hand leaves the window
//! exactly as it was.

use rune_kit::Kit;
use rune_theme_opencode as theme;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::sync::Mutex;
use std::sync::OnceLock;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::sync::atomic::{AtomicU8, Ordering};

/// The backdrop the desktop draws behind the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Material {
    /// No material: the window paints its own solid background.
    #[default]
    Off,
    /// Windows: Mica, a wallpaper tint. macOS: the popover vibrancy material. Wayland: the
    /// compositor's blur (see `backdrop`); the panel never offers this name there.
    Mica,
    /// Windows: Acrylic, a blur of the desktop. macOS: Liquid Glass (the popover material
    /// before macOS 26). Wayland: the compositor's blur, offered as `Blur`.
    Acrylic,
}

impl Material {
    pub const ALL: &'static [Material] = &[Material::Off, Material::Mica, Material::Acrylic];

    /// The name `config.kdl` stores.
    pub const FILE_NAME: &'static str = "window-material";

    /// What the settings row says under its label.
    pub const HELP: &'static str = if cfg!(target_os = "macos") {
        "The system's own vibrancy behind the window. Off keeps the solid background."
    } else if cfg!(target_os = "linux") {
        "The compositor's blur behind the window. Off keeps the solid background."
    } else {
        "Windows 11's Mica and Acrylic backdrops behind the window. Off keeps the solid background."
    };

    pub fn name(self) -> &'static str {
        match self {
            Material::Off => "off",
            Material::Mica => "mica",
            Material::Acrylic => "acrylic",
        }
    }

    pub fn from_name(name: &str) -> Option<Material> {
        Material::ALL
            .iter()
            .copied()
            .find(|material| material.name() == name)
    }

    /// The choices the settings panel offers. Windows and macOS each ask their system for two
    /// materials; a Wayland compositor has a single blur, so Linux names only that.
    #[cfg(not(target_os = "linux"))]
    pub fn choices() -> &'static [Material] {
        Material::ALL
    }

    #[cfg(target_os = "linux")]
    pub fn choices() -> &'static [Material] {
        &[Material::Off, Material::Acrylic]
    }

    /// The choice to show for this value where the platform names fewer of them, so a value
    /// written by hand for Windows or macOS still reads as the compositor's one blur.
    pub fn choice(self) -> Material {
        if cfg!(target_os = "linux") && self != Material::Off {
            return Material::Acrylic;
        }
        self
    }

    /// The label the settings page shows for this choice.
    pub fn label(self) -> &'static str {
        if cfg!(target_os = "macos") {
            match self {
                Material::Off => "Off",
                Material::Mica => "Vibrancy",
                Material::Acrylic => "Glass",
            }
        } else if cfg!(target_os = "linux") {
            match self {
                Material::Off => "Off",
                _ => "Blur",
            }
        } else {
            match self {
                Material::Off => "Off",
                Material::Mica => "Mica",
                Material::Acrylic => "Acrylic",
            }
        }
    }

    /// The whole-window backdrop Rune is asked for on this platform. macOS has none — its
    /// material is the element in `backdrop` — and neither does the web, so both map to
    /// `None` here. On Wayland both named materials are the one blur a compositor offers.
    pub fn backdrop(self) -> rune::WindowBackdrop {
        use rune::WindowBackdrop;
        match self {
            Material::Off => WindowBackdrop::None,
            Material::Mica if cfg!(target_os = "windows") => WindowBackdrop::Mica,
            Material::Mica if cfg!(target_os = "linux") => WindowBackdrop::Blur,
            Material::Acrylic if cfg!(target_os = "windows") => WindowBackdrop::Acrylic,
            Material::Acrylic if cfg!(target_os = "linux") => WindowBackdrop::Blur,
            _ => WindowBackdrop::None,
        }
    }

    /// The material the shell may actually draw against: the chosen one where the desktop
    /// drew the backdrop that was asked for, and `Off` where it did not. macOS decides by
    /// drawing the element's own fallback fill, so there the choice stands as written.
    pub fn active(chosen: Material, backdrop: rune::WindowBackdrop) -> Material {
        if chosen == Material::Off {
            return Material::Off;
        }
        if cfg!(target_os = "macos") {
            return chosen;
        }
        if backdrop.is_active() && backdrop == chosen.backdrop() {
            chosen
        } else {
            Material::Off
        }
    }

    /// The material the shell should paint for this build: `Off` in the hot build, whose
    /// launcher builds its own window and never applies a material, and the stored choice
    /// elsewhere.
    pub fn shell(self) -> Material {
        if cfg!(feature = "hot") {
            Material::Off
        } else {
            self
        }
    }

    /// Whether this window can draw a material at all, as Rune reports it for the surface on
    /// screen: a supported Windows backdrop (which rules out Windows 10 and the CPU painter),
    /// or a Wayland compositor whose blur protocol is present and currently capable.
    pub fn supported(cx: &rune::Cx<crate::app::App>) -> bool {
        // The hot launcher builds its own window, so a material choice would do nothing.
        if cfg!(feature = "hot") {
            return false;
        }
        if cfg!(target_os = "macos") {
            return true;
        }
        if cfg!(any(target_os = "windows", target_os = "linux")) {
            return cx.window_backdrop_supported(Self::probe());
        }
        false
    }

    /// The backdrop whose support decides whether the settings row is offered at all.
    fn probe() -> rune::WindowBackdrop {
        use rune::WindowBackdrop;
        if cfg!(target_os = "windows") {
            WindowBackdrop::Mica
        } else if cfg!(target_os = "linux") {
            WindowBackdrop::Blur
        } else {
            WindowBackdrop::None
        }
    }

    /// The alpha the shell's background takes while this material is on. The material is what
    /// the sidebar and the frame around the content card are made of, so the tint stays light
    /// enough to show it; the card itself is not tinted, so rows and text keep the background
    /// they were designed against.
    pub(crate) fn tint_alpha(self) -> Option<f32> {
        match self {
            Material::Off => None,
            // Wayland blur is untinted, so the shell keeps most of its own colour behind
            // text; DWM supplies a tint for Windows' Mica and Acrylic.
            Material::Mica | Material::Acrylic if cfg!(target_os = "linux") => Some(0.75),
            Material::Mica => Some(0.35),
            Material::Acrylic => Some(0.25),
        }
    }
}

/// The theme's kit, with the shell's background tinted while a material is on. `material` is
/// the one `active` resolved for this frame. Cached, because callers hold it as `&'static
/// Kit` for the lifetime of a frame, and a kit is cheap only once.
pub fn kit(dark: bool, material: Material) -> &'static Kit {
    static KITS: [[OnceLock<Kit>; 3]; 2] = [const { [const { OnceLock::new() }; 3] }; 2];
    KITS[usize::from(dark)][material as usize].get_or_init(|| {
        let mut kit = theme::kit(dark).clone();
        if let Some(alpha) = material.tint_alpha() {
            kit.c.bg_deep = kit.c.bg_deep.alpha(alpha);
        }
        kit
    })
}

/// The element that asks Rune for a native macOS material under the window's content. Windows
/// and Wayland ask for a whole-window backdrop instead, and the other platforms have nothing
/// to ask.
#[cfg(target_os = "macos")]
pub fn backdrop(material: Material) -> Option<rune::El> {
    use rune::SystemMaterial;
    let material = match material {
        Material::Off => return None,
        Material::Mica => SystemMaterial::Popover,
        Material::Acrylic => SystemMaterial::Glass,
    };
    Some(
        rune::el()
            .key("window-backdrop")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .system_material(material),
    )
}

#[cfg(not(target_os = "macos"))]
pub fn backdrop(_material: Material) -> Option<rune::El> {
    None
}

/// Creates the window so a material can be drawn behind it, and keeps its handle for applying
/// one when the setting changes while the app runs. Elsewhere the app is left as it was.
#[cfg(all(any(target_os = "windows", target_os = "linux"), not(feature = "hot")))]
pub fn configure<S: 'static>(app: rune::App<S>) -> rune::App<S> {
    app.window_options(rune::WindowOptions::default().transparent(true))
        .on_window(|window| remember(window.clone()))
}

/// A macOS material is drawn by an element under the content, which needs the window itself
/// to let it through.
#[cfg(all(target_os = "macos", not(feature = "hot")))]
pub fn configure<S: 'static>(app: rune::App<S>) -> rune::App<S> {
    app.window_options(rune::WindowOptions::default().transparent(true))
}

#[cfg(all(
    not(any(target_os = "windows", target_os = "macos", target_os = "linux")),
    not(feature = "hot")
))]
pub fn configure<S: 'static>(app: rune::App<S>) -> rune::App<S> {
    app
}

/// The window's native handle, kept across native creations so a changed setting can reach
/// the window that is on screen. Only the whole-window backdrop platforms need one: macOS is
/// driven by the view, and the web has no material.
#[cfg(any(target_os = "windows", target_os = "linux"))]
static WINDOW: OnceLock<Mutex<Option<rune::WindowHandle>>> = OnceLock::new();

/// The chosen material, for a window created after the choice was made.
#[cfg(any(target_os = "windows", target_os = "linux"))]
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Remembers a freshly created window and asks it for the material the app already chose.
/// Absent under `hot`, whose launcher builds its own window and never registers one here.
#[cfg(all(any(target_os = "windows", target_os = "linux"), not(feature = "hot")))]
pub fn remember(window: rune::WindowHandle) {
    *WINDOW.get_or_init(Default::default).lock().unwrap() = Some(window.clone());
    window.set_window_backdrop(remembered().backdrop());
}

#[cfg(all(any(target_os = "windows", target_os = "linux"), not(feature = "hot")))]
fn remembered() -> Material {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Material::Mica,
        2 => Material::Acrylic,
        _ => Material::Off,
    }
}

/// Applies a material to the window. A window that does not exist yet keeps the choice for
/// the one that opens; macOS is driven by the view's element, so there is nothing to apply
/// to, and a platform without materials keeps its solid background.
pub fn apply(material: Material) {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        CURRENT.store(material as u8, Ordering::Relaxed);
        if let Some(window) = WINDOW
            .get()
            .and_then(|window| window.lock().unwrap().clone())
        {
            window.set_window_backdrop(material.backdrop());
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = material;
}
