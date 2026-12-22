//! The user's Nautilus Scripts, offered in a Scripts submenu beside the extension items.
//!
//! Nautilus runs any executable file in the `nautilus/scripts` folder under the user's data
//! directory, whatever language its shebang names. Sheath lists them, and the subfolders that
//! become submenus, on the same background request as the extension items and starts the chosen
//! one detached, with the selection Nautilus gives a script: its paths as arguments, the view
//! folder as the working directory, and the `NAUTILUS_SCRIPT_*` variables in the environment.

use super::Item;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The resolved file a Script pointed at when listed, with enough identity to refuse a click
/// after the link or its target changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ScriptStamp {
    #[cfg(unix)]
    resolved: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    length: u64,
    #[cfg(unix)]
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl ScriptStamp {
    #[cfg(unix)]
    fn capture(path: &Path) -> Option<ScriptStamp> {
        use std::os::unix::fs::MetadataExt;

        let resolved = std::fs::canonicalize(path).ok()?;
        let metadata = std::fs::metadata(&resolved).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(ScriptStamp {
            resolved,
            device: metadata.dev(),
            inode: metadata.ino(),
            mode: metadata.mode(),
            length: metadata.len(),
            modified: metadata.modified().ok(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

/// Orders Scripts snapshots by when their folder listing started.
static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);

pub(super) fn snapshot_stamp() -> u64 {
    SNAPSHOTS.fetch_add(1, Ordering::Relaxed)
}

/// The folder Nautilus reads Scripts from, when this user has one.
pub(super) fn dir() -> Option<PathBuf> {
    if !super::supported() {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    dir_in(home.as_deref(), data_home.as_deref())
}

fn dir_in(home: Option<&Path>, data_home: Option<&Path>) -> Option<PathBuf> {
    super::paths::data_root(home, data_home).map(|root| root.join("nautilus").join("scripts"))
}

/// How many executable Scripts are installed, for the note the settings panel shows when there
/// are none. A subfolder is a submenu, not a Script.
pub(super) fn installed() -> usize {
    dir().map(|dir| count(&discover(&dir))).unwrap_or(0)
}

fn count(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| {
            if item.script.is_some() {
                1
            } else {
                count(&item.children)
            }
        })
        .sum()
}

/// The executables below one Scripts folder, by name, with subfolders as submenus. Hidden names
/// are skipped; a file needs execute access for this user. A symlink to a file is a Script, and
/// a symlinked folder is followed once by canonical path, so a link cannot walk back into the
/// tree.
#[cfg(unix)]
pub(super) fn discover(folder: &Path) -> Vec<Item> {
    discover_in(folder, &mut std::collections::HashSet::new())
}

#[cfg(unix)]
fn discover_in(folder: &Path, seen: &mut std::collections::HashSet<PathBuf>) -> Vec<Item> {
    let Ok(canonical) = std::fs::canonicalize(folder) else {
        return Vec::new();
    };
    if !seen.insert(canonical) {
        return Vec::new();
    }
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf, bool, Option<ScriptStamp>)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            let metadata = std::fs::metadata(&path).ok()?;
            if metadata.is_file() {
                if !executable(&path) {
                    return None;
                }
                let stamp = ScriptStamp::capture(&path)?;
                Some((name, path, false, Some(stamp)))
            } else if metadata.is_dir() {
                Some((name, path, true, None))
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    found
        .into_iter()
        .filter_map(|(name, path, is_folder, stamp)| {
            if !is_folder {
                return Some(Item {
                    extension: path.clone(),
                    name: name.clone(),
                    label: name,
                    sensitive: true,
                    script: Some(path),
                    script_stamp: stamp,
                    index: 0,
                    provider: 0,
                    position: 0,
                    token: String::new(),
                    name_bytes: Vec::new(),
                    children: Vec::new(),
                });
            }
            let children = discover_in(&path, seen);
            if children.is_empty() {
                return None;
            }
            Some(Item {
                extension: PathBuf::new(),
                name: name.clone(),
                label: name,
                sensitive: true,
                script: None,
                script_stamp: None,
                index: 0,
                provider: 0,
                position: 0,
                token: String::new(),
                name_bytes: Vec::new(),
                children,
            })
        })
        .collect()
}

#[cfg(not(unix))]
pub(super) fn discover(_folder: &Path) -> Vec<Item> {
    Vec::new()
}

/// Whether this user can execute the file, rather than whether some class has an execute bit.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated string, and `access` only reads it.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

/// Adds the Scripts submenu after the extension items, numbered into their preorder so the
/// window can address a leaf the same way it addresses an extension's item.
pub(super) fn append(items: &mut Vec<Item>, scripts: Vec<Item>) {
    if scripts.is_empty() {
        return;
    }
    let index = next_index(items);
    let mut children = scripts;
    let mut next = index + 1;
    number(&mut children, &mut next);
    items.push(Item {
        extension: PathBuf::new(),
        name: "scripts".to_owned(),
        label: "Scripts".to_owned(),
        sensitive: true,
        script: None,
        script_stamp: None,
        index,
        provider: 0,
        position: 0,
        token: String::new(),
        name_bytes: Vec::new(),
        children,
    });
}

/// Numbers a Scripts tree in preorder, the way the host numbers its items and the window
/// addresses them.
fn number(items: &mut [Item], next: &mut usize) {
    for item in items {
        item.index = *next;
        *next += 1;
        number(&mut item.children, next);
    }
}

fn next_index(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| item.index.max(next_index(&item.children)))
        .max()
        .map_or(0, |highest| highest + 1)
}

#[cfg(not(target_arch = "wasm32"))]
mod run;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use run::run;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scripts_folder_follows_xdg_data_home() {
        assert_eq!(
            dir_in(Some(Path::new("/home/me")), None),
            Some(PathBuf::from("/home/me/.local/share/nautilus/scripts"))
        );
        assert_eq!(
            dir_in(Some(Path::new("/home/me")), Some(Path::new("/data"))),
            Some(PathBuf::from("/data/nautilus/scripts"))
        );
        assert_eq!(dir_in(None, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn only_executable_files_are_scripts() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let write = |name: &str, mode: u32| {
            let path = dir.join(name);
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let alpha = write("alpha", 0o700);
        let spaced = write("z run.sh", 0o755);
        write("notes.txt", 0o644);
        write(".hidden", 0o755);
        std::fs::create_dir(dir.join("folder")).unwrap();
        std::fs::set_permissions(dir.join("folder"), std::fs::Permissions::from_mode(0o755))
            .unwrap();

        let found = discover(dir);
        assert_eq!(
            found
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "z run.sh"]
        );
        assert_eq!(found[0].script.as_deref(), Some(alpha.as_path()));
        assert_eq!(found[1].script.as_deref(), Some(spaced.as_path()));
        assert!(
            found
                .iter()
                .all(|item| item.sensitive && item.children.is_empty())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_needs_execute_access_for_this_user() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("group-only");
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o010)).unwrap();
        // The owner's execute bit is clear, so an ordinary user cannot run it. Root may run a
        // file with an execute bit in any class.
        // SAFETY: geteuid has no preconditions and reads no memory.
        let expected = unsafe { libc::geteuid() } == 0;
        assert_eq!(executable(&path), expected, "execute access decides");
    }

    #[cfg(unix)]
    #[test]
    fn subfolders_become_submenus() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let tools = dir.join("tools");
        std::fs::create_dir(&tools).unwrap();
        let inner = tools.join("inner");
        std::fs::write(&inner, "").unwrap();
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).unwrap();
        let notes = tools.join("notes.txt");
        std::fs::write(&notes, "").unwrap();
        std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::create_dir(dir.join("empty")).unwrap();
        // A linked folder is followed once; a link back to this one is skipped.
        std::os::unix::fs::symlink(dir, dir.join("loop")).unwrap();

        let found = discover(dir);
        assert_eq!(
            found
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["tools"]
        );
        assert_eq!(found[0].script, None, "a folder is a submenu");
        assert_eq!(found[0].children.len(), 1);
        assert_eq!(found[0].children[0].label, "inner");
        assert_eq!(
            found[0].children[0].script.as_deref(),
            Some(inner.as_path())
        );
        assert_eq!(count(&found), 1, "a subfolder is not a Script");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_subfolders_are_followed_once() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let shared = root.path().join("shared");
        std::fs::create_dir(&scripts).unwrap();
        std::fs::create_dir(&shared).unwrap();
        let run = shared.join("run");
        std::fs::write(&run, "").unwrap();
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&shared, scripts.join("again")).unwrap();
        std::os::unix::fs::symlink(&shared, scripts.join("shared")).unwrap();

        let found = discover(&scripts);
        assert_eq!(found.len(), 1, "the first link wins: {found:?}");
        assert_eq!(found[0].label, "again");
        assert_eq!(found[0].children[0].label, "run");
        assert_eq!(count(&found), 1);
    }

    #[test]
    fn scripts_follow_the_extension_items_in_the_preorder() {
        let extension = Item {
            extension: PathBuf::from("/ext/a.py"),
            name: "a".to_owned(),
            label: "A".to_owned(),
            sensitive: true,
            script: None,
            script_stamp: None,
            index: 0,
            provider: 0,
            position: 0,
            token: String::new(),
            name_bytes: Vec::new(),
            children: Vec::new(),
        };
        let script = Item {
            extension: PathBuf::from("/scripts/run"),
            name: "run".to_owned(),
            label: "run".to_owned(),
            sensitive: true,
            script: Some(PathBuf::from("/scripts/run")),
            script_stamp: None,
            index: 0,
            provider: 0,
            position: 0,
            token: String::new(),
            name_bytes: Vec::new(),
            children: Vec::new(),
        };
        let mut items = vec![extension];
        append(&mut items, vec![script]);
        assert_eq!(items[0].index, 0);
        assert_eq!(items[1].label, "Scripts");
        assert_eq!(items[1].index, 1);
        assert_eq!(items[1].children[0].index, 2);
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn a_script_whose_target_changed_is_not_run() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let shared = root.path().join("shared");
        let view = root.path().join("view");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(&view).unwrap();
        let target = shared.join("run");
        std::fs::write(&target, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&target, scripts.join("run")).unwrap();

        let found = discover(&scripts);
        assert_eq!(found.len(), 1);
        let item = &found[0];
        assert!(item.script_stamp.is_some(), "discovery records the target");
        let script = item.script.as_deref().unwrap();

        std::fs::remove_file(&target).unwrap();
        std::fs::write(&target, "#!/bin/sh\necho changed\nexit 1\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = run(item, script, &[], &view).unwrap_err();
        assert!(error.contains("changed"), "{error}");
    }

    #[test]
    fn nested_scripts_are_numbered_in_preorder() {
        let leaf = |name: &str| {
            let path = PathBuf::from(format!("/scripts/{name}"));
            Item {
                extension: path.clone(),
                name: name.to_owned(),
                label: name.to_owned(),
                sensitive: true,
                script: Some(path),
                script_stamp: None,
                index: 0,
                provider: 0,
                position: 0,
                token: String::new(),
                name_bytes: Vec::new(),
                children: Vec::new(),
            }
        };
        let folder = Item {
            extension: PathBuf::new(),
            name: "tools".to_owned(),
            label: "tools".to_owned(),
            sensitive: true,
            script: None,
            script_stamp: None,
            index: 0,
            provider: 0,
            position: 0,
            token: String::new(),
            name_bytes: Vec::new(),
            children: vec![leaf("inner"), leaf("other")],
        };
        let mut items = Vec::new();
        append(&mut items, vec![folder]);
        assert_eq!(items[0].index, 0, "Scripts comes first");
        assert_eq!(items[0].children[0].index, 1, "then its folder");
        assert_eq!(items[0].children[0].children[0].index, 2);
        assert_eq!(items[0].children[0].children[1].index, 3);
    }
}
