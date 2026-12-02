//! The user's Nautilus Scripts, offered in a Scripts submenu beside the extension items.
//!
//! Nautilus runs any executable file in the `nautilus/scripts` folder under the user's data
//! directory, whatever language its shebang names. Sheath lists them on the same background
//! request as the extension items and starts the chosen one detached, with the selection
//! Nautilus gives a script: its paths as arguments, the view folder as the working directory,
//! and the `NAUTILUS_SCRIPT_*` variables in the environment.

use super::Item;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
    super::data_root(home, data_home).map(|root| root.join("nautilus").join("scripts"))
}

/// How many Scripts are installed, for the note the settings panel shows when there are none.
pub(super) fn installed() -> usize {
    dir().map(|dir| discover(&dir).len()).unwrap_or(0)
}

/// The executables in one Scripts folder, by name. Hidden files, directories and files without
/// an execute bit are not Scripts; a symlink to an executable file is.
#[cfg(unix)]
pub(super) fn discover(folder: &Path) -> Vec<Item> {
    use std::os::unix::fs::PermissionsExt;

    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            let metadata = std::fs::metadata(&path).ok()?;
            if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
                return None;
            }
            Some((name, path))
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    found
        .into_iter()
        .enumerate()
        .map(|(index, (name, path))| Item {
            extension: path.clone(),
            name: name.clone(),
            label: name,
            sensitive: true,
            script: Some(path),
            index,
            children: Vec::new(),
        })
        .collect()
}

#[cfg(not(unix))]
pub(super) fn discover(_folder: &Path) -> Vec<Item> {
    Vec::new()
}

/// Adds the Scripts submenu after the extension items, numbered into their preorder so the
/// window can address a leaf the same way it addresses an extension's item.
pub(super) fn append(items: &mut Vec<Item>, scripts: Vec<Item>) {
    if scripts.is_empty() {
        return;
    }
    let index = next_index(items);
    let mut children = scripts;
    for (offset, child) in children.iter_mut().enumerate() {
        child.index = index + 1 + offset;
    }
    items.push(Item {
        extension: PathBuf::new(),
        name: "scripts".to_owned(),
        label: "Scripts".to_owned(),
        sensitive: true,
        script: None,
        index,
        children,
    });
}

fn next_index(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| item.index.max(next_index(&item.children)))
        .max()
        .map_or(0, |highest| highest + 1)
}

/// Runs one Script, detached from the window: it is a program the user chose, and it may
/// outlive the menu by any amount.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run(
    item: &Item,
    script: &Path,
    targets: &[PathBuf],
    folder: &Path,
) -> Result<(), String> {
    rune_tty::spawn_detached(command(script, targets, folder), &item.label)
}

/// The command Nautilus would start: the selected paths as arguments, the view folder as the
/// working directory, and the environment its Scripts receive.
#[cfg(not(target_arch = "wasm32"))]
fn command(script: &Path, targets: &[PathBuf], folder: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(script);
    command.args(targets).current_dir(folder);
    command.env(
        "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS",
        selected_paths(targets),
    );
    command.env("NAUTILUS_SCRIPT_SELECTED_URIS", selected_uris(targets));
    command.env("NAUTILUS_SCRIPT_CURRENT_URI", uri(folder));
    command
}

/// The selected paths, one per line, the way Nautilus exports them.
#[cfg(not(target_arch = "wasm32"))]
fn selected_paths(targets: &[PathBuf]) -> OsString {
    let mut out = OsString::new();
    for path in targets {
        out.push(path);
        out.push("\n");
    }
    out
}

/// The selected files' URIs, one per line.
#[cfg(not(target_arch = "wasm32"))]
fn selected_uris(targets: &[PathBuf]) -> String {
    let mut out = String::new();
    for path in targets {
        out.push_str(&uri(path));
        out.push('\n');
    }
    out
}

/// The `file://` URI GIO would make for a path, with the bytes a URI cannot carry escaped.
#[cfg(not(target_arch = "wasm32"))]
fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &byte in path.to_string_lossy().as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'/'
                    | b':'
                    | b'@'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
            )
        {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    fn env(command: &std::process::Command, name: &str) -> Option<String> {
        command
            .get_envs()
            .find(|(key, _)| key.to_string_lossy() == name)
            .and_then(|(_, value)| value)
            .map(|value| value.to_string_lossy().into_owned())
    }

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

    #[test]
    fn scripts_follow_the_extension_items_in_the_preorder() {
        let extension = Item {
            extension: PathBuf::from("/ext/a.py"),
            name: "a".to_owned(),
            label: "A".to_owned(),
            sensitive: true,
            script: None,
            index: 0,
            children: Vec::new(),
        };
        let script = Item {
            extension: PathBuf::from("/scripts/run"),
            name: "run".to_owned(),
            label: "run".to_owned(),
            sensitive: true,
            script: Some(PathBuf::from("/scripts/run")),
            index: 0,
            children: Vec::new(),
        };
        let mut items = vec![extension];
        append(&mut items, vec![script]);
        assert_eq!(items[0].index, 0);
        assert_eq!(items[1].label, "Scripts");
        assert_eq!(items[1].index, 1);
        assert_eq!(items[1].children[0].index, 2);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn file_uris_escape_what_a_uri_cannot_carry() {
        assert_eq!(
            uri(Path::new("/home/me/My Notes.txt")),
            "file:///home/me/My%20Notes.txt"
        );
        assert_eq!(uri(Path::new("/a/é#?.txt")), "file:///a/%C3%A9%23%3F.txt");
        assert_eq!(uri(Path::new("/")), "file:///");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_script_gets_the_selection_and_the_view_folder() {
        let script = Path::new("/scripts/Archive.sh");
        let folder = Path::new("/home/me/folder with space");
        let targets = [
            PathBuf::from("/home/me/a b.txt"),
            PathBuf::from("/home/me/é.txt"),
        ];
        let command = command(script, &targets, folder);
        assert_eq!(command.get_program(), script.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            targets
                .iter()
                .map(|path| path.as_os_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(command.get_current_dir(), Some(folder));
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS").as_deref(),
            Some("/home/me/a b.txt\n/home/me/é.txt\n")
        );
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_URIS").as_deref(),
            Some("file:///home/me/a%20b.txt\nfile:///home/me/%C3%A9.txt\n")
        );
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_CURRENT_URI").as_deref(),
            Some("file:///home/me/folder%20with%20space")
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_folder_script_gets_no_selection_and_the_view_folder() {
        let script = Path::new("/scripts/New Folder.sh");
        let folder = Path::new("/home/me/Projects");
        let command = command(script, &[], folder);
        assert_eq!(command.get_program(), script.as_os_str());
        assert_eq!(command.get_args().count(), 0);
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS"),
            Some(String::new())
        );
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_URIS"),
            Some(String::new())
        );
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_CURRENT_URI"),
            Some("file:///home/me/Projects".to_owned())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_menu_lists_scripts_in_a_submenu_and_activation_runs_one() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let view = root.path().join("view");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&view).unwrap();
        let target = view.join("notes with space.txt");
        std::fs::write(&target, "").unwrap();

        let script = scripts.join("record.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
{
  printf 'cwd=%s\n' "$PWD"
  printf 'paths=%s\n' "$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS"
  printf 'uris=%s\n' "$NAUTILUS_SCRIPT_SELECTED_URIS"
  printf 'current=%s\n' "$NAUTILUS_SCRIPT_CURRENT_URI"
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
} > "${0%/*}/marker"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut menu = super::super::Menu::at(Vec::new());
        menu.scripts = Some(scripts.clone());
        menu.open_files(std::slice::from_ref(&target), &view);
        for _ in 0..2_000 {
            if let Some(result) = menu.land() {
                result.expect("the Scripts are listed");
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let index = {
            let items = menu.items();
            assert_eq!(items.len(), 1, "one Scripts submenu: {items:?}");
            assert_eq!(items[0].label, "Scripts");
            assert_eq!(items[0].children.len(), 1);
            let leaf = &items[0].children[0];
            assert_eq!(leaf.label, "record.sh");
            assert_eq!(leaf.script.as_deref(), Some(script.as_path()));
            leaf.index
        };

        // The menu closes before its callback activates the item, so a closed menu still runs
        // the item its loaded answer holds.
        menu.close();
        menu.activate(index).expect("the script starts");
        let marker = scripts.join("marker");
        let started = Instant::now();
        while !marker.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "the script did not run"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let text = std::fs::read_to_string(&marker).unwrap();
        assert!(
            text.contains(&format!("cwd={}\n", view.display())),
            "{text}"
        );
        assert!(
            text.contains(&format!("arg={}\n", target.display())),
            "{text}"
        );
        assert!(
            text.contains(&format!("paths={}\n\n", target.display())),
            "{text}"
        );
        assert!(text.contains(&format!("current={}", uri(&view))), "{text}");
    }
}
