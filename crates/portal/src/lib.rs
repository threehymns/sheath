//! The `xdg-desktop-portal` `FileChooser` backend: the app's picker behind the desktop's own
//! file dialogs.
//!
//! `xdg-desktop-portal` activates this service, and every `OpenFile`, `SaveFile` or `SaveFiles`
//! call it serves becomes one `sheath --pick` child window. The translation between the two
//! vocabularies is `spec`, and the D-Bus half is `service`.

/// The backend's bus name.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.sheath";

/// The object path every portal backend serves.
pub const PATH: &str = "/org/freedesktop/portal/desktop";

/// The interface the session's `portals.conf` names.
pub const INTERFACE: &str = "org.freedesktop.impl.portal.FileChooser";

pub mod spec;

#[cfg(all(unix, not(target_os = "macos")))]
mod service;

/// Serves the backend for as long as the bus keeps it.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn serve() -> Result<(), String> {
    service::serve()
}

/// The backend is a D-Bus service, which only a Linux session has.
#[cfg(not(all(unix, not(target_os = "macos"))))]
pub fn serve() -> Result<(), String> {
    Err("The file-picker backend only runs on Linux.".to_owned())
}
