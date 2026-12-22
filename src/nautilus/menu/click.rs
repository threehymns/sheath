//! Runs a menu click only while the menu still offers the item and selection it drew.

use super::super::model::{Click, Item, find_item};
use super::Menu;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;

impl Menu {
    /// Binds a click on one of the drawn items to that item and the selection it was drawn
    /// for. None while the menu is still loading another selection.
    pub fn click(&self, item: &Item) -> Option<Click> {
        if self.shown.is_some() && self.shown != self.loaded {
            return None;
        }
        let ask = self.loaded.as_ref()?.clone();
        Some(Click {
            item: item.clone(),
            ask,
        })
    }

    /// Runs one of the items — a Script directly, or an extension's callback through the
    /// running host — for the item and selection the menu drew. A callback for a menu that
    /// already closed still runs while the same item and selection are loaded; a rebuild
    /// that changed or renumbered the item refuses the click instead of running another
    /// action under the old index. While another menu is shown and still loading, do nothing.
    pub fn activate(&mut self, click: &Click) -> Result<(), String> {
        if self.shown.is_some() && self.shown != self.loaded {
            return Ok(());
        }
        if self.loaded.as_ref() != Some(&click.ask) {
            return Err(
                "The selection changed before this action ran. Reopen the menu to choose it again."
                    .into(),
            );
        }
        let Some(item) = find_item(&self.items, click.item.index) else {
            return Ok(());
        };
        if item != &click.item {
            return Err(
                "The menu changed before this action ran. Reopen the menu to choose it again."
                    .into(),
            );
        }
        if item.script.is_some() {
            return self.host.activate(item, &click.ask);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let host = self.host.clone();
            let item = item.clone();
            let ask = click.ask.clone();
            let generation = self.loaded_generation;
            let (send, result) = mpsc::channel();
            std::thread::spawn(move || {
                let result = host.activate_at(&item, &ask, generation);
                let _ = send.send(result);
                host.wake();
            });
            self.activations.push(result);
            Ok(())
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err("A browser tab has no Nautilus extensions.".into())
        }
    }
}
