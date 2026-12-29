use super::*;

#[test]
fn the_portal_file_names_the_backend_and_its_one_interface() {
    let body = portal_body();
    assert!(body.contains("DBusName=org.freedesktop.impl.portal.desktop.sheath"));
    assert!(body.contains("Interfaces=org.freedesktop.impl.portal.FileChooser"));
}

#[test]
fn the_portal_file_is_selectable_on_any_desktop() {
    let body = portal_body();
    assert!(
        body.lines().any(|line| line == "UseIn="),
        "an empty UseIn names every desktop: {body:?}"
    );
}

#[test]
fn the_service_file_runs_this_binary_as_the_backend() {
    let body = service_body().unwrap();
    assert!(body.contains("Name=org.freedesktop.impl.portal.desktop.sheath"));
    assert!(
        body.contains("--portal"),
        "the service file starts the headless backend, not a window"
    );
}

#[test]
fn the_service_file_exec_is_this_binarys_absolute_path() {
    let body = service_body().unwrap();
    let exec = body
        .lines()
        .find_map(|line| line.strip_prefix("Exec="))
        .expect("the service file carries an Exec field");
    // The field is argv-quoted, then key-file-escaped: decode the escapes, drop the backend
    // flag, and unquote what is left, as the reader that starts the backend does.
    let decoded = unescape(exec);
    let decoded = decoded
        .strip_suffix(" --portal")
        .expect("Exec starts this binary as the backend");
    let quoted = decoded.starts_with('"') && decoded.ends_with('"');
    let path = if quoted {
        let mut unquoted = String::new();
        let mut chars = decoded[1..decoded.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                unquoted.push(chars.next().unwrap_or('\\'));
            } else {
                unquoted.push(c);
            }
        }
        unquoted
    } else {
        decoded.to_owned()
    };
    let exe = std::env::current_exe().unwrap();
    assert!(
        exe.is_absolute(),
        "the path Exec names is absolute: {exe:?}"
    );
    assert_eq!(
        path,
        exe.to_str().unwrap(),
        "Exec runs this binary, nowhere else"
    );
}

#[test]
fn install_writes_both_files_and_uninstall_removes_them() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let layout = layout_with(data, None).unwrap();
    let portal = layout.paths.portal.clone();
    let service = layout.paths.service.clone();
    assert!(layout.paths.legacy_portal.is_none());
    assert!(!layout.paths.from_env);

    install_in(&layout).unwrap();
    assert!(portal.is_file(), "the .portal file was written");
    assert!(service.is_file(), "the D-Bus service file was written");
    assert!(
        portal.starts_with(data),
        "nothing is written outside the data folder"
    );

    // Running install again replaces the files rather than failing.
    install_in(&layout).unwrap();

    uninstall_in(&layout.paths).unwrap();
    assert!(!portal.exists() && !service.exists(), "both files are gone");
    uninstall_in(&layout.paths).unwrap();
}

#[test]
fn uninstall_keeps_removing_after_one_path_fails() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths_with(dir.path(), None);
    let portal = paths.portal.clone();
    let service = paths.service.clone();
    std::fs::create_dir_all(&portal).unwrap();
    std::fs::write(portal.join("keep"), b"x").unwrap();
    std::fs::create_dir_all(service.parent().unwrap()).unwrap();
    std::fs::write(&service, "installed").unwrap();
    let error = uninstall_in(&paths).unwrap_err();
    assert!(error.contains("couldn’t remove"), "{error}");
    assert!(
        portal.is_dir(),
        "the folder at the portal path is left alone"
    );
    assert!(
        !service.exists(),
        "the other installed file is removed despite the failure"
    );
}

#[test]
fn uninstall_removes_files_without_a_config_folder() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let paths = paths_with(data, None);
    let portal = paths.portal.clone();
    let service = paths.service.clone();
    for path in [&portal, &service] {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, "installed").unwrap();
    }
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "portal::install::tests::uninstall_removes_files_without_a_config_folder_child",
            "--nocapture",
        ])
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DESKTOP_PORTAL_DIR")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_CURRENT_DESKTOP")
        .env("PATH", "")
        .env("XDG_DATA_HOME", data)
        .env("SHEA_UNINSTALL_TEST_DATA", data)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "the isolated uninstall failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!portal.exists() && !service.exists(), "both files are gone");
}

#[test]
fn uninstall_removes_files_without_a_config_folder_child() {
    let Some(data) = std::env::var_os("SHEA_UNINSTALL_TEST_DATA") else {
        return;
    };
    let data = std::path::PathBuf::from(data);
    let paths = paths_with(&data, None);
    assert!(
        paths.portal.is_file() && paths.service.is_file(),
        "the parent wrote both files"
    );
    uninstall().unwrap();
    assert!(
        !paths.portal.exists() && !paths.service.exists(),
        "both files are gone"
    );
}

#[test]
fn install_never_touches_portals_conf() {
    let data_dir = tempfile::tempdir().unwrap();
    let scan_dir = tempfile::tempdir().unwrap();
    let data = data_dir.path();
    let scan = scan_dir.path();
    // The scan folder's layout names a portals.conf install can be checked against: the
    // no-scan layout's conf follows the real environment, so no sentinel could guard it.
    let layout = layout_with(data, Some(scan)).unwrap();
    let sentinel = b"[preferred]\norg.freedesktop.impl.portal.FileChooser=gtk\n";
    std::fs::write(&layout.conf, sentinel).unwrap();

    install_in(&layout).unwrap();
    assert_eq!(
        std::fs::read(&layout.conf).unwrap(),
        sentinel,
        "install only prints the snippet for portals.conf; it never writes the file"
    );
    assert!(
        layout.paths.portal.is_file(),
        "the .portal file was written"
    );
    assert!(
        layout.paths.service.is_file(),
        "the D-Bus service file was written"
    );
}

#[test]
fn a_session_scan_folder_gets_the_portal_file_and_the_snippet_beside_it() {
    let data_dir = tempfile::tempdir().unwrap();
    let scan_dir = tempfile::tempdir().unwrap();
    let data = data_dir.path();
    let scan = scan_dir.path();
    let layout = layout_with(data, Some(scan)).unwrap();
    assert!(layout.paths.from_env);
    assert_eq!(layout.paths.portal, scan.join(PORTAL_FILE));
    assert_eq!(
        layout.conf,
        scan.join("portals.conf"),
        "the generic portals.conf in the scan folder"
    );
    assert_eq!(
        layout.paths.legacy_portal.as_deref(),
        Some(portal_file(data).as_path()),
        "a portal file an earlier install left in the data folder"
    );
    assert_eq!(
        layout.paths.service,
        service_file(data),
        "the service file still follows the data folder"
    );

    // The session's own configuration, when it has one, is the file to name.
    std::fs::write(scan.join("proscenium-portals.conf"), "[preferred]\n").unwrap();
    assert_eq!(
        conf_for(scan, "Proscenium"),
        scan.join("proscenium-portals.conf"),
        "the desktop's own portals.conf in the scan folder"
    );

    let legacy = portal_file(data);
    if let Some(parent) = legacy.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&legacy, "left behind").unwrap();
    install_in(&layout).unwrap();
    assert!(
        layout.paths.portal.is_file(),
        "the .portal file is in the scan folder"
    );
    assert!(
        layout.paths.service.is_file(),
        "the service file was written"
    );

    uninstall_in(&layout.paths).unwrap();
    assert!(
        !layout.paths.portal.exists(),
        "the scan folder's portal file is gone"
    );
    assert!(!legacy.exists(), "the data folder's leftover is gone too");
    assert!(!layout.paths.service.exists(), "the service file is gone");
}

#[test]
fn the_desktops_own_portals_conf_wins_in_lookup_order() {
    let dir = tempfile::tempdir().unwrap();
    let scan = dir.path();
    assert_eq!(conf_for(scan, "Budgie:GNOME"), scan.join("portals.conf"));
    std::fs::write(scan.join("gnome-portals.conf"), "[preferred]\n").unwrap();
    assert_eq!(
        conf_for(scan, "Budgie:GNOME"),
        scan.join("gnome-portals.conf"),
        "the first desktop with a file of its own wins"
    );
    std::fs::write(scan.join("budgie-portals.conf"), "[preferred]\n").unwrap();
    assert_eq!(
        conf_for(scan, "Budgie:GNOME"),
        scan.join("budgie-portals.conf"),
        "the most specific desktop comes first"
    );
    assert_eq!(
        conf_for(scan, "GNOME:Budgie"),
        scan.join("gnome-portals.conf"),
        "the order follows XDG_CURRENT_DESKTOP"
    );
    assert_eq!(
        conf_for(scan, "KDE"),
        scan.join("portals.conf"),
        "a desktop with no file of its own falls back to the generic name"
    );
}

#[test]
fn an_empty_or_relative_scan_folder_is_ignored() {
    assert_eq!(absolute_dir(PathBuf::from("")), None);
    assert_eq!(absolute_dir(PathBuf::from("relative/portals")), None);
    let dir = tempfile::tempdir().unwrap();
    let absolute = dir.path().to_path_buf();
    assert_eq!(absolute_dir(absolute.clone()), Some(absolute));
}

#[test]
fn a_path_with_spaces_is_quoted_and_a_simple_one_is_not() {
    assert_eq!(quote(Path::new("/usr/bin/sheath")), "/usr/bin/sheath");
    assert_eq!(quote(Path::new("/home/a b/sheath")), "\"/home/a b/sheath\"");
    assert_eq!(
        quote(Path::new("/home/a$b/sheath")),
        "\"/home/a$b/sheath\"",
        "D-Bus does not expand a dollar sign, so it is not escaped"
    );
}

/// The text a key-file reader hands on, after decoding the escapes [`escape`] writes.
fn unescape(value: &str) -> String {
    let mut text = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => text.push('\n'),
            Some('r') => text.push('\r'),
            Some('t') => text.push('\t'),
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    text
}

#[test]
fn a_path_with_quotes_newlines_and_backslashes_survives_the_service_file() {
    for path in [
        Path::new("/home/a\"b/sheath"),
        Path::new("/home/a\\b/sheath"),
        Path::new("/home/a\nb/sheath"),
        Path::new("/home/a\tb/sheath"),
        Path::new("/home/a\\\"\nb\\/sheath"),
    ] {
        let escaped = exec_path(path);
        assert!(
            !escaped.contains(['\n', '\r', '\t']),
            "{path:?} keeps its value on one line"
        );
        assert_eq!(
            unescape(&escaped),
            quote(path),
            "{path:?} is the argv word the backend is started with"
        );
    }
}

#[test]
fn the_service_file_is_three_lines_whatever_the_path_holds() {
    let body = service_body().unwrap();
    assert_eq!(body.lines().count(), 3);
    assert!(
        body.lines().all(|line| !line.contains('\t')),
        "no field spills onto another line"
    );
}

#[test]
fn an_environment_listing_yields_its_scan_folder() {
    assert_eq!(
        portal_dir_of("XDG_FOO=1\nXDG_DESKTOP_PORTAL_DIR=/run portals\nXDG_BAR=2\n"),
        Some(PathBuf::from("/run portals"))
    );
    assert_eq!(
        portal_dir_of("XDG_DESKTOP_PORTAL_DIR=\n"),
        None,
        "an empty value names no folder"
    );
    assert_eq!(
        portal_dir_of("XDG_DESKTOP_PORTAL_DIR=relative/portals\n"),
        None,
        "a relative value names nothing the portal could find"
    );
    assert_eq!(portal_dir_of("XDG_FOO=1\n"), None);
}

#[test]
fn a_version_banner_yields_its_numbers() {
    assert_eq!(version_of("xdg-desktop-portal 1.20.3"), Some((1, 20, 3)));
    assert_eq!(version_of("1.18.4-1"), Some((1, 18, 4)));
    assert_eq!(version_of("unknown"), None);
}
