use super::{nearest_folder, resolved_leaf};
use std::fs;

#[test]
fn the_word_after_a_double_dash_is_the_place_even_when_it_looks_like_a_flag() {
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        super::start_arg(&words(&["--", "-notes"])),
        Some("-notes"),
        "after `--` a dash-led word is the folder it names"
    );
    assert_eq!(
        super::start_arg(&words(&["--snap", "x.png", "--", "/tmp"])),
        Some("/tmp"),
        "words before the terminator are skipped as flags and their values"
    );
    assert_eq!(
        super::start_arg(&words(&["--snap"])),
        None,
        "no terminator and no bare word names no place"
    );
    assert_eq!(super::start_arg(&words(&["--"])), None);
    assert_eq!(
        super::start_arg(&words(&["/tmp"])),
        Some("/tmp"),
        "without a terminator the first bare word still wins"
    );
}

#[test]
fn a_parent_resolves_but_the_leaf_is_left_as_spelled() {
    let dir = tempfile::tempdir().unwrap();
    let me = dir.path().join("me");
    fs::create_dir(&me).unwrap();
    let expected = fs::canonicalize(&me).unwrap();
    assert_eq!(
        resolved_leaf(&dir.path().join("me").join("..").join("me")),
        Some(expected.clone())
    );
    #[cfg(unix)]
    {
        // A link alias of the folder is a different leaf, never its target.
        std::os::unix::fs::symlink(&me, dir.path().join("alias")).unwrap();
        assert_eq!(
            resolved_leaf(&dir.path().join("alias")),
            Some(fs::canonicalize(dir.path()).unwrap().join("alias"))
        );
        assert_ne!(resolved_leaf(&dir.path().join("alias")), Some(expected));
    }
}

#[test]
fn a_folder_that_has_gone_opens_the_nearest_one_that_has_not() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("notes.md"), "x").unwrap();

    assert_eq!(nearest_folder(&nested), Some(nested.clone()));
    assert_eq!(
        nearest_folder(&nested.join("notes.md")),
        Some(nested.clone()),
        "a file opens the folder that holds it"
    );
    assert_eq!(
        nearest_folder(&nested.join("gone").join("deeper")),
        Some(nested.clone()),
        "a folder that has gone opens its nearest surviving parent"
    );
    assert_eq!(
        nearest_folder(&dir.path().join("gone")),
        Some(dir.path().to_path_buf())
    );
}

#[cfg(unix)]
#[test]
fn a_launcher_that_exits_badly_is_reported_and_one_still_running_is_handed_off() {
    use std::process::Command;
    use std::time::Duration;

    assert!(
        super::spawn_bounded(Command::new("true"), "thing", Duration::from_secs(2)).is_ok(),
        "a launcher that exits cleanly is a successful open"
    );
    let failure =
        super::spawn_bounded(Command::new("false"), "thing", Duration::from_secs(2)).unwrap_err();
    assert!(
        failure.contains("Couldn’t open thing"),
        "a launcher that exits badly says so at once: {failure}"
    );
    let mut slow = Command::new("sleep");
    slow.arg("5");
    assert!(
        super::spawn_bounded(slow, "thing", Duration::from_millis(50)).is_ok(),
        "a launcher still running past the wait has handed off and is left detached"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_show_items_uri_escapes_what_a_uri_cannot_say() {
    use std::path::Path;

    assert_eq!(
        super::file_uri(Path::new("/tmp/a b.txt")),
        "file:///tmp/a%20b.txt"
    );
    assert_eq!(
        super::file_uri(Path::new("/tmp/a#b.txt")),
        "file:///tmp/a%23b.txt",
        "a `#` ends a URI's path if it is left bare"
    );
    assert_eq!(
        super::file_uri(Path::new("/tmp/100%.txt")),
        "file:///tmp/100%25.txt",
        "a literal percent must not read as an escape"
    );
    assert_eq!(
        super::file_uri(Path::new("/tmp/naïve.txt")),
        "file:///tmp/na%C3%AFve.txt",
        "a non-ASCII name travels as its UTF-8 bytes, escaped"
    );
    assert_eq!(
        super::file_uri(Path::new("/tmp/dir/")),
        "file:///tmp/dir/",
        "a folder's own trailing slash stays a slash"
    );
    assert_eq!(
        super::file_uri(Path::new("/tmp/a+b&c=d.txt")),
        "file:///tmp/a%2Bb%26c%3Dd.txt"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_relative_path_is_made_absolute_before_it_is_named() {
    let uri = super::show_uri(std::path::Path::new("a b.txt"));

    assert!(uri.starts_with("file:///"), "an absolute URI: {uri}");
    assert!(uri.ends_with("/a%20b.txt"), "the name, encoded: {uri}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_bus_with_nothing_behind_it_selects_nothing() {
    assert!(
        !super::show_items_at(
            Some("unix:path=/nonexistent/sheath-test-bus"),
            "file:///tmp"
        ),
        "no bus at the address is a caller fallback, not an error to report"
    );
}

/// Real-`FileManager1` proof: inert unless `SHEATH_TEST_FILEMANAGER=1`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a real FileManager1 provider on the session bus (SHEATH_TEST_FILEMANAGER=1)"]
fn show_items_answers_through_a_real_file_manager() {
    if std::env::var("SHEATH_TEST_FILEMANAGER").ok().as_deref() != Some("1") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.md");
    fs::write(&file, "x").unwrap();

    assert!(
        super::show_in_file_manager(&file),
        "a real file manager on the session bus answered ShowItems without error \
         for {}",
        file.display()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn reveal_still_succeeds_when_no_file_manager_selects_the_item() {
    // With no `xdg-open` on PATH there is nothing to assert.
    let on_path = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join("xdg-open").is_file()))
        .unwrap_or(false);
    if !on_path {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.md");
    fs::write(&file, "x").unwrap();

    // Bounded fallback: success, or the promptly-failing launcher's error.
    match super::reveal_external(&file) {
        Ok(()) => {}
        Err(error) => assert!(
            error.contains("Couldn’t open"),
            "a promptly-failing launcher is the bounded error: {error}"
        ),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_home_missing_at_first_resolution_expands_once_it_appears() {
    // The case points HOME at a folder that does not exist yet, so it runs in a child
    // test binary with its own environment: no parallel test in this process ever sees
    // a missing home.
    const CHILD: &str = "SHEATH_TEST_HOME_EXPANSION_CHILD";
    const CASE: &str =
        "app::paths::tests::a_home_missing_at_first_resolution_expands_once_it_appears";
    if std::env::var_os(CHILD).is_some() {
        let Some(home) = std::env::var_os("HOME") else {
            panic!("the parent points HOME at the missing case home");
        };
        let home = std::path::PathBuf::from(home);
        let row = home.join("file1");
        assert_eq!(super::cached_home_path(), None);
        assert!(
            !crate::rules::path_match("~/file1", &row.to_string_lossy()),
            "a ~/ pattern prepared against a missing home cannot match under it"
        );
        fs::create_dir(&home).unwrap();
        assert_eq!(
            super::cached_home_path().as_deref(),
            Some(home.as_path()),
            "preparing again revalidates the cached miss once the folder exists"
        );
        assert!(
            crate::rules::path_match("~/file1", &row.to_string_lossy()),
            "and a ~/ pattern prepared then matches under the home"
        );
        return;
    }

    let parent = tempfile::tempdir().unwrap();
    let home = parent.path().join("home");
    let Ok(exe) = std::env::current_exe() else {
        panic!("current_exe gives the test binary path");
    };
    let mut command = std::process::Command::new(exe);
    command
        .arg("--exact")
        .arg(CASE)
        .arg("--nocapture")
        .env("HOME", &home)
        .env(CHILD, "1");
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "the child home-expansion case failed:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore]
fn perf_is_home_path() {
    let home = tempfile::tempdir().unwrap();
    let nested = home.path().join("a").join("b").join("c");
    fs::create_dir_all(&nested).unwrap();
    // SAFETY: the bench runs alone (`--test-threads=1`); HOME is restored below.
    let previous = std::env::var_os("HOME");
    unsafe { std::env::set_var("HOME", home.path()) };
    let started = std::time::Instant::now();
    let mut hits = 0usize;
    for _ in 0..100_000 {
        hits += usize::from(super::is_home_path(&nested));
    }
    let elapsed = started.elapsed();
    unsafe {
        match &previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }
    println!(
        "perf_is_home_path: 100000 calls in {elapsed:?} ({:.1} ns/call, hits={hits})",
        elapsed.as_nanos() as f64 / 100_000.0
    );
    assert_eq!(hits, 0, "a folder nested under home is not home itself");
}
