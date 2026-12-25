use super::sheets::validate_name;
use super::{App, Location, Sheet, SheetKind};
use crate::places::{Place, Section};
use rune::{PointerPress, TextEdit};
use std::path::{Path, PathBuf};

pub struct PlaceMenu {
    pub id: String,
    pub press: PointerPress,
}

pub struct DriveMenu {
    pub id: String,
    pub press: PointerPress,
}

pub struct PlaceRename {
    pub id: String,
    pub edit: TextEdit,
}

// `SidebarRow::renaming` takes a plain function, so the field is reached through the app.
pub fn place_rename_edit(s: &mut App) -> &mut TextEdit {
    &mut s
        .place_rename
        .as_mut()
        .expect("only the renaming row binds the field")
        .edit
}

impl App {
    /// Writes the sidebar and reports a failed write, so a reorder the next launch will not see
    /// is not lost silently.
    fn save_places(&mut self) {
        // A picker changes nothing on disk, the sidebar file included: a place taken out of the
        // dialog's sidebar, or added to it, is not a change for the browser's next launch.
        if self.pick.is_some() {
            return;
        }
        self.places.save();
        let error = self.places.error().map(str::to_owned);
        self.report_state(crate::places::FILE, error);
    }

    /// Opens a folder the browser let the user share, adding it to the sidebar.
    pub fn accept_granted_folder(&mut self, path: PathBuf) {
        if self.places.insert(
            Section::Favourites,
            0,
            std::slice::from_ref(&path),
            &self.drives,
        ) {
            self.save_places();
        }
        self.navigate(path);
    }

    // Fallback for reorder callers without probed sidebar slots.
    #[allow(dead_code)]
    pub fn move_place(&mut self, section: Section, from: usize, to: usize) {
        let places = &mut self.places;
        let drives = &self.drives;
        if places.reorder(section, from, to, drives) {
            self.save_places();
        }
    }

    pub fn move_place_slots(&mut self, section: Section, from: usize, to: usize, slots: &[usize]) {
        if self.places.reorder_slots(section, from, to, slots) {
            self.save_places();
        }
    }

    pub fn add_places(&mut self, section: Section, index: usize, ids: &[String]) {
        let paths: Vec<PathBuf> = ids
            .iter()
            .filter_map(|id| self.listing.find(id))
            .map(|entry| entry.path.clone())
            .collect();
        if self.places.insert(section, index, &paths, &self.drives) {
            self.save_places();
        }
    }

    pub fn add_places_slots(
        &mut self,
        section: Section,
        index: usize,
        ids: &[String],
        slots: &[usize],
    ) {
        let paths: Vec<PathBuf> = ids
            .iter()
            .filter_map(|id| self.listing.find(id))
            .map(|entry| entry.path.clone())
            .collect();
        if self.places.insert_slots(section, index, &paths, slots) {
            self.save_places();
        }
    }

    pub fn add_places_by_paths_slots(
        &mut self,
        section: Section,
        index: usize,
        paths: &[PathBuf],
        slots: &[usize],
    ) {
        if self.pick.is_some() {
            return;
        }
        if self.places.insert_slots(section, index, paths, slots) {
            self.save_places();
        }
    }

    /// Puts the folder on screen at the top of the sidebar's favourites.
    pub fn add_current_place(&mut self) {
        let path = self.cwd.clone();
        if self
            .places
            .insert(Section::Favourites, 0, &[path], &self.drives)
        {
            self.save_places();
        }
    }

    pub fn open_place(&mut self, path: PathBuf) {
        self.commit_place_rename();
        if crate::vfs::is_dir(&path) {
            self.navigate(path);
        } else if crate::vfs::exists(&path) {
            self.reveal_in_folder(path);
        }
    }

    /// The folder a place opens right now: a volume follows its drive's mountpoint.
    pub fn place_live_path(&self, place: &Place) -> PathBuf {
        place.live_path(&self.drives)
    }

    /// The place's live folder, syncing a volume's stored path to its drive's mountpoint
    /// when the drive has remounted elsewhere. The sync goes through `move_path`, so a
    /// derived name follows and the file is written (a picker writes nothing).
    fn resolve_place_path(&mut self, id: &str) -> Option<PathBuf> {
        let place = self.places.get(id)?;
        let live = place.live_path(&self.drives);
        if place.is_volume() && live != place.path {
            let old = place.path.clone();
            if self.places.move_path(&old, &live) {
                self.save_places();
            }
        }
        Some(live)
    }

    /// Opens the place named `id` at its live folder. A known but unmounted volume mounts
    /// first, like its drive row: opening it is how a mount is asked for anywhere.
    pub fn open_place_by_id(&mut self, id: &str) {
        self.commit_place_rename();
        if self.places.get(id).is_some_and(|place| place.is_volume())
            && self
                .drives
                .find(id)
                .is_some_and(|drive| !drive.is_mounted())
        {
            // A picker never mounts: pressing an unmounted volume's place there does
            // nothing, where `open_drive` would start the mount. (`open_drive` guards
            // the same case for a drive row press; a mounted volume still opens.)
            if self.pick.is_some() {
                return;
            }
            self.open_drive(id);
            return;
        }
        let Some(path) = self.resolve_place_path(id) else {
            return;
        };
        self.open_place(path);
    }

    pub fn open_place_menu(&mut self, id: String, press: PointerPress) {
        self.commit_place_rename();
        self.drive_menu = None;
        // A picker only browses: its sidebar places offer no menu, since the items that
        // would change the sidebar or close the dialog stay out of a dialog.
        self.place_menu = if self.pick.is_some() {
            None
        } else {
            Some(PlaceMenu { id, press })
        };
    }

    pub fn open_drive_menu(&mut self, id: String, press: PointerPress) {
        self.commit_place_rename();
        self.place_menu = None;
        // A menu belongs to a mounted drive alone: pressing an unmounted drive row mounts
        // it, and a picker offers no drive menu at all.
        let mounted = self
            .drives
            .find(&id)
            .is_some_and(|drive| drive.is_mounted());
        self.drive_menu = if self.pick.is_none() && mounted {
            Some(DriveMenu { id, press })
        } else {
            None
        };
    }

    pub fn close_drive_menu(&mut self) {
        self.drive_menu = None;
    }

    /// Closes the drive menu when its drive is gone or no longer mounted: the menu belongs
    /// to a mounted drive alone, and its Eject and Open Terminal Here items need a live
    /// mountpoint. Returns whether the menu was closed.
    pub(crate) fn close_stale_drive_menu(&mut self) -> bool {
        let Some(menu) = &self.drive_menu else {
            return false;
        };
        let mounted = self
            .drives
            .find(&menu.id)
            .is_some_and(|drive| drive.is_mounted());
        if mounted {
            return false;
        }
        self.drive_menu = None;
        true
    }

    pub fn eject_menu_drive(&mut self) {
        let Some(menu) = self.drive_menu.take() else {
            return;
        };
        self.unmount_drive(&menu.id);
    }

    pub fn reveal_menu_drive(&mut self) {
        let Some(menu) = self.drive_menu.take() else {
            return;
        };
        let Some(mount) = self
            .drives
            .find(&menu.id)
            .and_then(|drive| drive.mountpoint.clone())
        else {
            return;
        };
        self.reveal_in_folder(mount);
    }

    pub fn open_terminal_menu_drive(&mut self) {
        let Some(menu) = self.drive_menu.take() else {
            return;
        };
        let Some(mount) = self
            .drives
            .find(&menu.id)
            .and_then(|drive| drive.mountpoint.clone())
        else {
            return;
        };
        self.open_terminal_at(mount);
    }

    pub fn begin_menu_place_rename(&mut self) {
        let Some(menu) = self.place_menu.take() else {
            return;
        };
        let Some(name) = self.places.get(&menu.id).map(|place| place.name.clone()) else {
            return;
        };
        let mut edit = TextEdit::new(name.clone());
        edit.set_selection(0, name.len());
        edit.focused = true;
        self.place_rename = Some(PlaceRename { id: menu.id, edit });
    }

    pub fn begin_menu_place_rename_on_disk(&mut self) {
        let Some(menu) = self.place_menu.take() else {
            return;
        };
        let Some(place) = self.places.get(&menu.id) else {
            return;
        };
        // A volume's folder belongs to its drive, and the temp folder to the system:
        // neither is renamed from the sidebar, whatever the menu managed to offer.
        if place.is_volume() || menu.id == "temp" {
            return;
        }
        let Some(name) = place
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return;
        };
        let mut edit = TextEdit::new(name.clone());
        edit.set_selection(0, name.len());
        edit.focused = true;
        self.sheet = Some(Sheet {
            kind: SheetKind::RenamePlace,
            targets: vec![menu.id],
            name,
            edit,
            error: None,
        });
    }

    pub fn rename_place_on_disk(&mut self, sheet: &Sheet) -> Result<(), String> {
        let Some(id) = sheet.targets.first() else {
            return Err("That place is no longer in the sidebar.".into());
        };
        let place = self
            .places
            .get(id)
            .ok_or_else(|| "That place is no longer in the sidebar.".to_owned())?;
        if place.is_volume() || id == "temp" {
            return Err("That place can’t be renamed on disk.".into());
        }
        let old_path = place.path.clone();
        if crate::app::is_home_path(&old_path) {
            return Err("The home folder can’t be renamed on disk.".into());
        }
        let missing = || "That place can’t be renamed on disk.".to_owned();
        let old_name = old_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(missing)?;
        let folder = old_path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(missing)?;
        let new_name = sheet.edit.text.trim().to_owned();
        validate_name(&new_name)?;
        if new_name == old_name {
            return Ok(());
        }
        let new_path = folder.join(&new_name);
        // `lexists`, not `exists`: a dangling link already holds the name, and renaming
        // onto it would replace the link rather than fail. The canonical-same allowance
        // below still passes the place's own folder spelled another way.
        if crate::vfs::lexists(&new_path) {
            let same = crate::vfs::canonicalize(&new_path)
                .ok()
                .zip(crate::vfs::canonicalize(&old_path).ok())
                .is_some_and(|(a, b)| a == b);
            if !same {
                return Err(format!("An item named “{new_name}” already exists here."));
            }
        }
        crate::vfs::rename(&old_path, &new_path)
            .map_err(|err| format!("Couldn’t rename “{old_name}”: {err}"))?;
        let old_id = id.clone();
        self.places.move_path(&old_path, &new_path);
        self.save_places();
        self.views.move_path(&old_path, &new_path);
        let error = self.views.error().map(str::to_owned);
        self.report_state(crate::views::FILE, error);
        self.places_at.remove(&old_id);
        let under_old = self.cwd.strip_prefix(&old_path).map(Path::to_path_buf);
        match under_old {
            Ok(rest) => self.navigate(new_path.join(rest)),
            Err(_) if folder == self.cwd => {
                self.pending_select = Some((vec![super::entry::row_id(None, &new_name)], true));
                if !self.is_scanning() {
                    self.reload();
                }
            }
            Err(_) => {}
        }
        for step in &mut self.history {
            let Location::Folder(path) = step else {
                continue;
            };
            if let Ok(rest) = path.strip_prefix(&old_path) {
                *path = new_path.join(rest);
            }
        }
        self.clear_error();
        Ok(())
    }

    pub fn commit_place_rename(&mut self) {
        let Some(rename) = self.place_rename.take() else {
            return;
        };
        let name = rename.edit.text.trim();
        if !name.is_empty() && self.places.rename(&rename.id, name) {
            self.save_places();
        }
    }

    pub fn cancel_place_rename(&mut self) {
        self.place_rename = None;
    }

    pub fn close_place_menu(&mut self) {
        self.place_menu = None;
    }

    pub fn reveal_menu_place(&mut self) {
        let Some(menu) = self.place_menu.take() else {
            return;
        };
        let Some(path) = self.resolve_place_path(&menu.id) else {
            return;
        };
        self.reveal_in_folder(path);
    }

    pub fn eject_menu_place(&mut self) {
        let Some(menu) = self.place_menu.take() else {
            return;
        };
        self.unmount_drive(&menu.id);
    }

    pub fn remove_menu_place(&mut self) {
        let Some(menu) = self.place_menu.take() else {
            return;
        };
        if self.places.remove(&menu.id) {
            self.save_places();
            self.places_at.remove(&menu.id);
        }
    }

    fn reveal_in_folder(&mut self, path: PathBuf) {
        let Some(parent) = path.parent().map(std::path::Path::to_path_buf) else {
            return;
        };
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return;
        };
        self.navigate(parent);
        self.pending_select = Some((vec![super::entry::row_id(None, &name)], true));
        if !self.is_scanning() {
            self.reload();
        }
    }
}
