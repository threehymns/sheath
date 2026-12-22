//! Runs Nautilus Scripts with the selection, view folder, and environment Nautilus gives them.

use super::Item;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Runs one Script, detached from the window: it is a program the user chose, and it may
/// outlive the menu by any amount.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run(
    item: &Item,
    script: &Path,
    targets: &[PathBuf],
    folder: &Path,
) -> Result<(), String> {
    if !still_offered(item, script) {
        return Err(
            "This Script changed or is no longer available. Reopen the menu to run it.".into(),
        );
    }
    rune_tty::spawn_detached(command(script, targets, folder), &item.label)
}

/// Whether the path still resolves to the file the menu offered, unchanged in place.
fn still_offered(item: &Item, script: &Path) -> bool {
    #[cfg(unix)]
    {
        use super::{ScriptStamp, executable};

        item.script.as_deref() == Some(script)
            && item.script_stamp.as_ref().is_some_and(|offered| {
                ScriptStamp::capture(script).as_ref() == Some(offered) && executable(script)
            })
    }
    #[cfg(not(unix))]
    {
        let _ = (item, script);
        true
    }
}

/// The command Nautilus would start: the selected files as arguments, the view folder as the
/// working directory, and the environment its Scripts receive.
#[cfg(not(target_arch = "wasm32"))]
fn command(script: &Path, targets: &[PathBuf], folder: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(script);
    command.args(targets.iter().map(|path| argument(path, folder)));
    command.current_dir(folder);
    command.env(
        "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS",
        selected_paths(targets),
    );
    command.env("NAUTILUS_SCRIPT_SELECTED_URIS", selected_uris(targets));
    command.env("NAUTILUS_SCRIPT_CURRENT_URI", uri(folder));
    command
}

/// Files inside the view folder go by their relative name, as Nautilus passes them; files
/// outside it keep their absolute path.
#[cfg(not(target_arch = "wasm32"))]
fn argument<'a>(path: &'a Path, folder: &Path) -> &'a Path {
    path.strip_prefix(folder).unwrap_or(path)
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
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        escape_byte(byte, &mut out);
    }
    out
}

#[cfg(all(not(unix), not(target_arch = "wasm32")))]
fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &byte in path.to_string_lossy().as_bytes() {
        escape_byte(byte, &mut out);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn escape_byte(byte: u8, out: &mut String) {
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

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn file_uris_keep_non_utf8_path_bytes() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(OsStr::from_bytes(b"/home/me/\xff.txt"));
        assert_eq!(uri(path), "file:///home/me/%FF.txt");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_script_gets_the_selection_and_the_view_folder() {
        let script = Path::new("/scripts/Archive.sh");
        let folder = Path::new("/home/me/folder with space");
        let targets = [
            PathBuf::from("/home/me/folder with space/a b.txt"),
            PathBuf::from("/home/me/é.txt"),
            PathBuf::from("/other/out.txt"),
        ];
        let command = command(script, &targets, folder);
        assert_eq!(command.get_program(), script.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["a b.txt", "/home/me/é.txt", "/other/out.txt"].map(std::ffi::OsStr::new)
        );
        assert_eq!(command.get_current_dir(), Some(folder));
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS").as_deref(),
            Some("/home/me/folder with space/a b.txt\n/home/me/é.txt\n/other/out.txt\n")
        );
        assert_eq!(
            env(&command, "NAUTILUS_SCRIPT_SELECTED_URIS").as_deref(),
            Some(
                "file:///home/me/folder%20with%20space/a%20b.txt\n\
                 file:///home/me/%C3%A9.txt\n\
                 file:///other/out.txt\n"
            )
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
    fn a_reopened_menu_sees_scripts_changed_meanwhile() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let view = root.path().join("view");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&view).unwrap();
        let old = scripts.join("old.sh");
        std::fs::write(&old, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut menu = crate::nautilus::Menu::at(Vec::new());
        menu.scripts = Some(scripts.clone());
        menu.open_folder(&view);
        land(&mut menu);
        assert_eq!(labels(&menu), vec!["old.sh".to_owned()]);

        menu.close();
        std::fs::remove_file(&old).unwrap();
        let new = scripts.join("new.sh");
        std::fs::write(&new, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        menu.open_folder(&view);
        assert_eq!(
            labels(&menu),
            vec!["old.sh".to_owned()],
            "the cached Scripts show before the rescan lands"
        );

        let started = Instant::now();
        while labels(&menu) != vec!["new.sh".to_owned()] {
            menu.land_scripts();
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "the rescan did not land: {:?}",
                labels(&menu)
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_menu_script_gets_no_selection_and_the_view_folder() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let view = root.path().join("view");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&view).unwrap();
        let script = scripts.join("here.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
{
  printf 'cwd=%s\n' "$PWD"
  printf 'paths=%s\n' "$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS"
  printf 'current=%s\n' "$NAUTILUS_SCRIPT_CURRENT_URI"
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
} > "${0%/*}/marker.tmp"
mv "${0%/*}/marker.tmp" "${0%/*}/marker"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut menu = crate::nautilus::Menu::at(Vec::new());
        menu.scripts = Some(scripts.clone());
        menu.open_folder(&view);
        for _ in 0..2_000 {
            if let Some(result) = menu.land() {
                result.expect("the Scripts are listed");
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let click = {
            let items = menu.items();
            assert_eq!(items.len(), 1, "one Scripts submenu: {items:?}");
            assert_eq!(items[0].label, "Scripts");
            assert_eq!(items[0].children.len(), 1);
            assert_eq!(items[0].children[0].label, "here.sh");
            menu.click(&items[0].children[0])
                .expect("the Script can be clicked")
        };

        // A delayed callback still has the loaded answer after the menu closes.
        menu.close();
        menu.activate(&click).expect("the script starts");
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
        assert!(text.contains("paths=\n"), "no selection: {text}");
        assert!(text.contains(&format!("current={}", uri(&view))), "{text}");
        assert!(!text.contains("arg="), "no argv: {text}");
    }

    /// Waits for the menu's first answer, as the window's poll would.
    #[cfg(unix)]
    fn land(menu: &mut crate::nautilus::Menu) {
        use std::time::Duration;

        for _ in 0..2_000 {
            menu.land_scripts();
            if let Some(result) = menu.land() {
                result.expect("the Scripts are listed");
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the menu did not answer");
    }

    #[cfg(unix)]
    fn labels(menu: &crate::nautilus::Menu) -> Vec<String> {
        menu.items()
            .iter()
            .find(|item| item.label == "Scripts")
            .map(|item| {
                item.children
                    .iter()
                    .map(|item| item.label.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(unix)]
    #[test]
    fn a_menu_lists_scripts_in_a_submenu_and_activation_runs_one() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let tools = scripts.join("tools");
        let view = root.path().join("view");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::create_dir_all(&view).unwrap();
        let target = view.join("notes with space.txt");
        std::fs::write(&target, "").unwrap();

        let script = tools.join("record.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
{
  printf 'cwd=%s\n' "$PWD"
  printf 'paths=%s\n' "$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS"
  printf 'uris=%s\n' "$NAUTILUS_SCRIPT_SELECTED_URIS"
  printf 'current=%s\n' "$NAUTILUS_SCRIPT_CURRENT_URI"
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
} > "${0%/*}/marker.tmp"
mv "${0%/*}/marker.tmp" "${0%/*}/marker"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut menu = crate::nautilus::Menu::at(Vec::new());
        menu.scripts = Some(scripts.clone());
        menu.open_files(std::slice::from_ref(&target), &view);
        for _ in 0..2_000 {
            if let Some(result) = menu.land() {
                result.expect("the Scripts are listed");
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let click = {
            let items = menu.items();
            assert_eq!(items.len(), 1, "one Scripts submenu: {items:?}");
            assert_eq!(items[0].label, "Scripts");
            assert_eq!(items[0].children.len(), 1);
            let folder = &items[0].children[0];
            assert_eq!(folder.label, "tools");
            assert_eq!(folder.script, None);
            assert_eq!(folder.children.len(), 1);
            let leaf = &folder.children[0];
            assert_eq!(leaf.label, "record.sh");
            assert_eq!(leaf.script.as_deref(), Some(script.as_path()));
            menu.click(leaf).expect("the Script can be clicked")
        };

        // The real callback activates while the menu is still shown, then closes it.
        menu.activate(&click).expect("the script starts");
        menu.close();
        let marker = tools.join("marker");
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
            text.contains("arg=notes with space.txt\n"),
            "arguments are relative to the view folder: {text}"
        );
        assert!(
            text.contains(&format!("paths={}\n\n", target.display())),
            "{text}"
        );
        assert!(text.contains(&format!("current={}", uri(&view))), "{text}");
    }
}
