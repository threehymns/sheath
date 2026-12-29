use super::{App, home_dir, root_dir};
use crate::drives::{DriveAction, Finished};
use std::path::{Path, PathBuf};

impl App {
    /// Opens a drive, mounting it first when it is not mounted yet. An unmounted drive starts
    /// its mount on a worker; the finished command opens the folder from `finish_drive`.
    ///
    /// The folder is opened with `navigate` rather than `open_place`, which asks the disk whether
    /// the path is a folder: a drive that has gone to sleep can sit for seconds over that answer,
    /// and the window must not wait for it.
    pub fn open_drive(&mut self, id: &str) {
        // A picker reads drives but never mounts or unmounts one: its row press on an
        // unmounted drive does nothing (a picker offers no drive menu, and this closes the
        // row-press bypass). A mounted drive still opens, as reading it.
        if self.pick.is_some()
            && self
                .drives
                .find(id)
                .is_some_and(|drive| !drive.is_mounted())
        {
            return;
        }
        match self.drives.mount(id) {
            Ok(Some(path)) => {
                self.clear_error();
                self.navigate(path);
            }
            // A worker is mounting (or already was): remember where the window is now, so a
            // mount that lands after it moves elsewhere does not yank it back.
            Ok(None) => {
                let cwd = self.cwd.clone();
                self.drives.remember_open_from(id, &cwd);
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Unmounts a drive. A folder on the drive leaves it first, so the window never shows a
    /// path that has just gone away.
    pub fn unmount_drive(&mut self, id: &str) {
        // As in `open_drive`: a picker never unmounts, whatever presses its row or button.
        if self.pick.is_some() {
            return;
        }
        match self.drives.unmount(id) {
            Ok(Some(mounted)) => {
                self.clear_error();
                self.leave_drive(&mounted);
            }
            Ok(None) => {}
            Err(error) => self.error = Some(error),
        }
    }

    /// Lands a worker's answer: opens a newly mounted drive, or leaves a folder on one that has
    /// just been unmounted.
    pub(crate) fn finish_drive(&mut self, finished: Finished) {
        if let Some(error) = finished.error {
            self.error = Some(error);
            return;
        }
        // A command without an error normally names its folder; a malformed or older answer
        // that does not has nothing to open or leave, so it only clears any stale error.
        let Some(path) = finished.path else {
            self.clear_error();
            return;
        };
        self.clear_error();
        match finished.action {
            DriveAction::Mount => {
                // Open it only when the window is still where opening it was asked for and
                // the list still resolves this drive to the folder the worker mounted at.
                // Recording the folder rather than a generation accepts that leaving and
                // coming back to the same folder still opens the drive. A mount no opening
                // was asked for keeps opening it, as it always has.
                let still_wanted = match &finished.open_from {
                    None => true,
                    Some(from) => {
                        from == &self.cwd
                            && self
                                .drives
                                .find(&finished.id)
                                .and_then(|drive| drive.path())
                                == Some(path.as_path())
                    }
                };
                if still_wanted {
                    self.navigate(path);
                }
            }
            DriveAction::Unmount => self.leave_drive(&path),
        }
    }

    /// Follows the mounts a probe found gone or moved: a window inside one follows the same
    /// drive to its new mountpoint keeping the rest of its path, or leaves the drive when it
    /// has no new mountpoint. Returns whether the window moved.
    pub(crate) fn follow_gone_mounts(&mut self, gone: &[(PathBuf, Option<PathBuf>)]) -> bool {
        let mut moved = false;
        for (old, new) in gone {
            let Ok(rest) = self.cwd.strip_prefix(old) else {
                continue;
            };
            let rest = rest.to_path_buf();
            match new {
                Some(new_mount) => self.navigate(new_mount.join(rest)),
                None => self.leave_drive(old),
            }
            moved = true;
        }
        moved
    }

    fn leave_drive(&mut self, mounted: &Path) {
        if self.cwd.starts_with(mounted) {
            self.navigate(home_dir().unwrap_or_else(root_dir));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::App;
    use crate::drives::{DriveAction, Finished};
    use crate::settings::Settings;

    #[test]
    fn a_finished_drive_without_a_folder_is_ignored_instead_of_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.error = Some("an earlier error".into());
        app.finish_drive(Finished {
            id: "drive-1".into(),
            action: DriveAction::Mount,
            path: None,
            error: None,
            open_from: None,
        });
        assert_eq!(app.error, None);
    }
}
