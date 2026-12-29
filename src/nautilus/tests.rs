use super::*;
use std::path::{Path, PathBuf};

#[test]
fn scripts_survive_a_failed_extension_host() {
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
    let answer = Answer::new(
        Ask::Folder(PathBuf::from("/view")),
        Err("python3 is missing".into()),
        vec![script],
        0,
        0,
    );
    assert_eq!(answer.error.as_deref(), Some("python3 is missing"));
    assert!(
        answer.base.is_empty(),
        "the host failed, so it has no items"
    );
    let items = combine(answer.base, answer.scripts);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "Scripts");
    assert_eq!(items[0].children[0].label, "run");
}

#[cfg(unix)]
#[test]
fn the_data_folders_follow_the_xdg_order_and_only_keep_absolute_system_paths() {
    let dirs = dirs_in(
        Some(Path::new("/home/me")),
        None,
        "/usr/local/share:/usr/share:relative/share",
    );
    assert_eq!(
        dirs,
        vec![
            PathBuf::from("/home/me/.local/share/nautilus-python/extensions"),
            PathBuf::from("/usr/local/share/nautilus-python/extensions"),
            PathBuf::from("/usr/share/nautilus-python/extensions"),
        ],
        "the user's folder comes first, and a relative data folder is ignored"
    );

    let dirs = dirs_in(
        Some(Path::new("/home/me")),
        Some(Path::new("/data")),
        "/usr/share",
    );
    assert_eq!(
        dirs.first(),
        Some(&PathBuf::from("/data/nautilus-python/extensions")),
        "XDG_DATA_HOME replaces the home fallback"
    );
}

#[cfg(unix)]
#[test]
fn an_empty_xdg_data_dirs_uses_the_default_roots() {
    let dirs = dirs_in(Some(Path::new("/home/me")), None, "");
    assert_eq!(
        dirs,
        vec![
            PathBuf::from("/home/me/.local/share/nautilus-python/extensions"),
            PathBuf::from("/usr/local/share/nautilus-python/extensions"),
            PathBuf::from("/usr/share/nautilus-python/extensions"),
        ],
        "an empty XDG_DATA_DIRS means the specification's defaults"
    );
}

#[cfg(unix)]
#[test]
fn python_lookup_skips_regular_files_without_execute_access() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first");
    let second = root.path().join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    let blocked = first.join("python3");
    let usable = second.join("python3");
    std::fs::write(&blocked, "").unwrap();
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&usable, "").unwrap();
    std::fs::set_permissions(&usable, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths([first.as_path(), second.as_path()]).unwrap();
    assert_eq!(python_in(OsStr::new(&path)), Some(usable));
    assert_eq!(
        python_in(OsStr::new(&OsString::from(""))),
        None,
        "an empty PATH finds nothing"
    );
}

#[test]
fn a_user_extension_shadows_the_system_one_of_the_same_name() {
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("user/nautilus/extensions-4");
    let system = root.path().join("system/nautilus/extensions-4");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(user.join("nautilus-git.py"), "").unwrap();
    std::fs::write(system.join("nautilus-git.py"), "").unwrap();
    std::fs::write(system.join("nautilus-open.py"), "").unwrap();
    std::fs::write(system.join("nautilus-built.so"), "").unwrap();
    std::fs::write(system.join("notes.txt"), "").unwrap();

    let found = python_extensions(&[user.clone(), system.clone()]);
    assert_eq!(
        found,
        vec![
            user.join("nautilus-git.py"),
            system.join("nautilus-open.py"),
        ],
        "the user's copy beats the system's, and only Python modules are loadable"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn items_default_to_enabled_when_the_host_leaves_the_field_out() {
    let items = parse("/ext/a.py\t0\ta\tA\t1\n/ext/a.py\t0\tb\tB\t0\n/ext/a.py\t0\tc\tC\n");
    assert!(items[0].sensitive);
    assert!(!items[1].sensitive);
    assert!(
        items[2].sensitive,
        "an older host has no field, so the item is enabled"
    );
}

#[cfg(target_os = "linux")]
mod host;

#[cfg(target_os = "linux")]
mod activation;

#[cfg(target_os = "linux")]
mod menu;

#[cfg(target_os = "linux")]
mod protocol;
