use super::*;

#[test]
fn the_portal_file_names_the_backend_and_its_one_interface() {
    let body = portal_body();
    assert!(body.contains("DBusName=org.freedesktop.impl.portal.desktop.sheath"));
    assert!(body.contains("Interfaces=org.freedesktop.impl.portal.FileChooser"));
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
fn the_service_file_is_named_after_the_name_it_activates() {
    assert_eq!(service_file_name(), format!("{BUS}.service"));
}

#[test]
fn install_writes_both_files_and_uninstall_removes_them() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let layout = layout_with(data, None);
    let portal = layout.portal.clone();
    let service = layout.service.clone();
    assert!(layout.legacy_portal.is_none());
    assert!(!layout.from_env);

    install_in(&layout).unwrap();
    assert!(portal.is_file(), "the .portal file was written");
    assert!(service.is_file(), "the D-Bus service file was written");
    assert!(
        portal.starts_with(data),
        "nothing is written outside the data folder"
    );

    // Running install again replaces the files rather than failing.
    install_in(&layout).unwrap();

    uninstall_in(&layout).unwrap();
    assert!(!portal.exists() && !service.exists(), "both files are gone");
    uninstall_in(&layout).unwrap();
}

#[test]
fn a_session_scan_folder_gets_the_portal_file_and_the_snippet_beside_it() {
    let data_dir = tempfile::tempdir().unwrap();
    let scan_dir = tempfile::tempdir().unwrap();
    let data = data_dir.path();
    let scan = scan_dir.path();
    let layout = layout_with(data, Some(scan));
    assert!(layout.from_env);
    assert_eq!(layout.portal, scan.join(PORTAL_FILE));
    assert_eq!(
        layout.conf,
        scan.join("portals.conf"),
        "the generic portals.conf in the scan folder"
    );
    assert_eq!(
        layout.legacy_portal.as_deref(),
        Some(portal_file(data).as_path()),
        "a portal file an earlier install left in the data folder"
    );
    assert_eq!(
        layout.service,
        service_file(data),
        "the service file still follows the data folder"
    );

    // The session's own configuration, when it has one, is the file to name.
    std::fs::write(scan.join("proscenium-portals.conf"), "[preferred]\n").unwrap();
    assert_eq!(
        layout_with(data, Some(scan)).conf,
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
        layout.portal.is_file(),
        "the .portal file is in the scan folder"
    );
    assert!(layout.service.is_file(), "the service file was written");

    uninstall_in(&layout).unwrap();
    assert!(
        !layout.portal.exists(),
        "the scan folder's portal file is gone"
    );
    assert!(!legacy.exists(), "the data folder's leftover is gone too");
    assert!(!layout.service.exists(), "the service file is gone");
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

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// The two subprocess probes an install with `XDG_DESKTOP_PORTAL_DIR` unset pays before it
// writes anything: asking the systemd user manager for its environment, and asking
// `xdg-desktop-portal` its version for the advisory warning in `install_in`. Each sample is
// one call — a subprocess per sample is the cost being measured, so there is no inner loop —
// and the baseline is `portal_dir_env` with the variable set in-process, which answers from
// the environment alone and spawns nothing.
//
// Run with:
// cargo test --release perf_portal_install_probes -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_portal_install_probes() {
    use std::hint::black_box;
    use std::time::Instant;

    // Warm up, untimed: the first spawn of each also pays the loader's first-touch cost.
    black_box(manager_portal_dir());
    black_box(portal_version());

    let mut manager = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        black_box(manager_portal_dir());
        manager.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let mut version = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        black_box(portal_version());
        version.push(at.elapsed().as_secs_f64() * 1e3);
    }

    // SAFETY: the bench runs alone (`--test-threads=1`); the variable is restored below,
    // as in `perf_is_home_path` in `app::paths`.
    let previous = std::env::var_os("XDG_DESKTOP_PORTAL_DIR");
    unsafe { std::env::set_var("XDG_DESKTOP_PORTAL_DIR", "/tmp/sheath-portal-probes") };
    black_box(portal_dir_env());
    let mut env_set = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        black_box(portal_dir_env());
        env_set.push(at.elapsed().as_secs_f64() * 1e3);
    }
    unsafe {
        match &previous {
            Some(value) => std::env::set_var("XDG_DESKTOP_PORTAL_DIR", value),
            None => std::env::remove_var("XDG_DESKTOP_PORTAL_DIR"),
        }
    }

    let manager_ms = median_ms(&mut manager);
    let version_ms = median_ms(&mut version);
    let env_ms = median_ms(&mut env_set);
    eprintln!(
        "perf_portal_install_probes manager_portal_dir: median {manager_ms:.3} ms/call \
         ({:.0} ns/call); portal_version: median {version_ms:.3} ms/call ({:.0} ns/call); \
         portal_dir_env (XDG_DESKTOP_PORTAL_DIR set) baseline: median {env_ms:.3} ms/call \
         ({:.0} ns/call)",
        manager_ms * 1e6,
        version_ms * 1e6,
        env_ms * 1e6
    );
}
