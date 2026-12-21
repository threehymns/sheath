//! The user's Nautilus (GNOME Files) extensions, offered as menu items and columns.
//!
//! Nautilus loads extensions as native modules: `.so` files in its `extensions-4` folder that
//! register GObject providers, whichever language compiled them. Python is a bridge rather
//! than a Nautilus feature: nautilus-python is one of those modules, and it embeds CPython to
//! import the scripts in the `nautilus-python/extensions` data folders. Those scripts are the
//! only user-installable extensions, so they are the ones Sheath hosts; loading the native
//! modules would take a GObject host of its own. The scripts run in a child Python (`host.py`,
//! embedded below) that stands in for nautilus-python and reports the items they would add to a
//! menu. Only Linux has Nautilus, and the feature stays off until the user turns it on.
//!
//! Nautilus also runs any executable in the `nautilus/scripts` data folder, in whatever
//! language its shebang names. Those are listed in a Scripts submenu on the same background
//! request and started directly, without Python.
//!
//! Starting the host costs more than a frame, so the items are listed on a background request
//! for the selection the window is on. A menu that opens then reads what has already landed;
//! it never waits on Python. The host itself is long-lived: extensions load once, so their
//! timers and monitors keep running and an `items-updated` signal comes from the same provider
//! instances that answered the listing. An extension action is sent to that host, so its
//! callback also runs on the provider instance that offered it.

mod columns;
mod host;
mod menu;
mod model;
mod parse;
mod paths;
mod scripts;
mod submenus;
#[cfg(test)]
mod tests;

pub use columns::{Attributes, COLUMN_WIDTH, Columns};
pub use host::Host;
pub use menu::Menu;
pub use model::{Click, Column, Item};
pub use paths::{installed, installed_scripts, python, supported};

#[cfg(test)]
use menu::Answer;
#[cfg(test)]
use model::{Ask, combine};
#[cfg(test)]
use parse::parse;
#[cfg(test)]
use paths::{dirs_in, python_extensions, python_in};

/// A host over the given extension folders, for tests that must not scan the user's own.
#[cfg(test)]
pub(crate) fn test_host(dirs: Vec<std::path::PathBuf>) -> std::sync::Arc<Host> {
    std::sync::Arc::new(host::Host::new(dirs))
}
