use crate::vfs;
#[cfg(all(not(target_arch = "wasm32"), not(unix)))]
use rune_tty::spawn_detached as spawn_reaped;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::Command;

pub(super) fn start_location() -> Option<(PathBuf, Option<String>)> {
    let arg = start_arg(rune::extra_args())?;
    let path = absolute(PathBuf::from(arg));
    // One stat decides file, folder or neither: asking twice would re-stat a sleeping
    // or network volume before the first frame.
    match vfs::metadata(&path) {
        Ok(meta) if meta.is_file() => {
            let parent = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(root_dir);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some((parent, Some(name)))
        }
        Ok(meta) if meta.is_dir() => Some((path, None)),
        _ => None,
    }
}

/// The place named on the command line: first word after `--`, else first non-flag.
fn start_arg(args: &[String]) -> Option<&str> {
    if let Some(separator) = args.iter().position(|arg| arg == "--") {
        return args.get(separator + 1).map(|s| s.as_str());
    }
    args.iter()
        .find(|arg| !arg.starts_with('-'))
        .map(|s| s.as_str())
}

pub(super) fn default_location() -> PathBuf {
    home_dir().unwrap_or_else(cwd)
}

/// `std::env::current_dir` panics on wasm; the web build's tree hangs from `/`.
fn cwd() -> PathBuf {
    #[cfg(target_arch = "wasm32")]
    {
        root_dir()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::current_dir().unwrap_or_else(|_| root_dir())
    }
}

pub(crate) fn absolute(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        cwd().join(&path)
    }
}

/// The closest folder at or above `path` that exists now.
pub(crate) fn nearest_folder(path: &Path) -> Option<PathBuf> {
    let mut candidate = if vfs::is_dir(path) {
        Some(path)
    } else {
        path.parent()
    };
    while let Some(probe) = candidate {
        if vfs::is_dir(probe) {
            return Some(probe.to_path_buf());
        }
        candidate = probe.parent();
    }
    None
}

#[cfg(target_arch = "wasm32")]
pub fn home_dir() -> Option<PathBuf> {
    Some(vfs::home())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| vfs::is_dir(p))
}

/// `path` with its parent resolved and its leaf left as spelled (a link alias stays itself).
fn resolved_leaf(path: &Path) -> Option<PathBuf> {
    let leaf = path.file_name()?;
    let parent = path.parent()?;
    vfs::canonicalize(parent)
        .ok()
        .map(|parent| parent.join(leaf))
}

/// Home's resolutions, cached under its env value (read every call; a different value
/// recomputes): `is_home_path` runs per frame while a place menu is open.
#[derive(Clone)]
struct HomeCache {
    key: PathBuf,
    home: Option<PathBuf>,
    resolved: Option<PathBuf>,
    canonical: Option<PathBuf>,
}

static HOME_CACHE: std::sync::Mutex<Option<HomeCache>> = std::sync::Mutex::new(None);

fn cached_home() -> Option<HomeCache> {
    #[cfg(target_arch = "wasm32")]
    let key = home_dir()?;
    #[cfg(not(target_arch = "wasm32"))]
    let key = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    let mut cache = HOME_CACHE.lock().ok()?;
    if cache.as_ref().is_some_and(|c| c.key == key) {
        return cache.clone();
    }
    let home = home_dir().filter(|h| h == &key);
    let entry = HomeCache {
        resolved: home.as_deref().and_then(resolved_leaf),
        canonical: home.as_ref().and_then(|h| vfs::canonicalize(h).ok()),
        home,
        key,
    };
    *cache = Some(entry.clone());
    Some(entry)
}

/// The home folder `cached_home` resolved, without re-statting it per call.
pub fn cached_home_path() -> Option<PathBuf> {
    cached_home().and_then(|cached| cached.home)
}

/// Whether `path` is home, spelled however it came: an equivalent spelling counts, but a
/// link alias stays renameable; a symlinked `HOME` protects its real directory below.
pub fn is_home_path(path: &Path) -> bool {
    let Some(cached) = cached_home() else {
        return false;
    };
    let Some(home) = cached.home else {
        return false;
    };
    let candidate = resolved_leaf(path);
    if matches!((&candidate, &cached.resolved), (Some(p), Some(h)) if p == h) {
        return true;
    }
    if path == home.as_path() {
        return true;
    }
    let (Some(candidate), Some(home)) = (candidate, cached.canonical) else {
        return false;
    };
    if candidate == home {
        return true;
    }
    // A differently cased spelling of the same folder (a place stored as `/Users/alice`
    // for `/Users/Alice`) is home on a case-insensitive volume, whose lookup resolves the
    // leaf's real casing — but only when the leaf itself is no link: an alias keeps its
    // own name and stays renameable, case differences in the parent already resolved by
    // `resolved_leaf`, and on a case-sensitive volume the lookup simply fails.
    !vfs::is_symlink(&candidate)
        && matches!(vfs::canonicalize(&candidate), Ok(resolved) if resolved == home)
}

#[cfg(target_arch = "wasm32")]
pub fn root_dir() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(not(target_arch = "wasm32"))]
pub fn root_dir() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/")
    }
    #[cfg(not(unix))]
    {
        home_dir()
            .and_then(|home| home.ancestors().last().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("C:\\"))
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn open_external(_path: &Path) -> Result<(), String> {
    Err("A browser tab can’t open files from the demo folder.".into())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn reveal_external(_path: &Path) -> Result<(), String> {
    Err("A browser tab has no file manager to reveal in.".into())
}

/// Starts the launcher with a bounded wait (still running then: reaped detached; exited
/// badly: an error). Stdio is nulled, as the detached spawner's is.
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn spawn_bounded(
    mut command: Command,
    label: &str,
    wait: std::time::Duration,
) -> Result<(), String> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            let deadline = std::time::Instant::now() + wait;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => return Ok(()),
                    Ok(Some(status)) => {
                        return Err(format!("Couldn’t open {label}: {status}"));
                    }
                    Ok(None) if std::time::Instant::now() >= deadline => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                        return Ok(());
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(err) => return Err(format!("Couldn’t open {label}: {err}")),
                }
            }
        }
        Err(err) => Err(format!("Couldn’t open {label}: {err}")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn open_external(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(path);
    let label = path.display().to_string();
    #[cfg(unix)]
    let launched = spawn_bounded(command, &label, std::time::Duration::from_millis(750));
    #[cfg(not(unix))]
    let launched = spawn_reaped(command, &label);
    launched
}

/// A `file://` URI for a path, percent-encoded as the portal's are.
#[cfg(target_os = "linux")]
fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(*byte as char)
            }
            byte => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

#[cfg(target_os = "linux")]
fn show_uri(path: &Path) -> String {
    file_uri(&absolute(path.to_path_buf()))
}

/// Asks the session bus's file manager to show `path` selected (`ShowItems`); every refusal
/// is the silent `false` fallback. Bounded wait on a helper thread.
#[cfg(target_os = "linux")]
fn show_in_file_manager(path: &Path) -> bool {
    let uri = show_uri(path);
    let (sent, reply) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(show_items_at(None, &uri));
    });
    matches!(
        reply.recv_timeout(std::time::Duration::from_secs(2)),
        Ok(true)
    )
}

#[cfg(target_os = "linux")]
fn show_items_at(address: Option<&str>, uri: &str) -> bool {
    let connection = match address {
        Some(address) => zbus::blocking::connection::Builder::address(address)
            .and_then(|builder| builder.build()),
        None => zbus::blocking::Connection::session(),
    };
    let Ok(connection) = connection else {
        return false;
    };
    connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowItems",
            &(vec![uri.to_owned()], ""),
        )
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn reveal_external(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.arg("-R").arg(path);
        let label = path.display().to_string();
        return spawn_bounded(command, &label, std::time::Duration::from_millis(750));
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        return spawn_reaped(command, &path.display().to_string());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        #[cfg(target_os = "linux")]
        if show_in_file_manager(path) {
            return Ok(());
        }
        let target = if vfs::is_dir(path) {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        };
        let mut command = Command::new("xdg-open");
        command.arg(&target);
        let label = target.display().to_string();
        spawn_bounded(command, &label, std::time::Duration::from_millis(750))
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = path;
        Err("This platform has no file manager to reveal in.".into())
    }
}

#[cfg(test)]
mod tests {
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
        let failure = super::spawn_bounded(Command::new("false"), "thing", Duration::from_secs(2))
            .unwrap_err();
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
}
