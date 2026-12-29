mod contract;
mod perf;

use super::session::{DisplayCache, cached_display, pick_display, wayland_session};
use super::*;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use zbus::Connection;
use zbus::zvariant::Structure;

struct TestBus {
    child: Child,
    address: String,
    _config: tempfile::TempDir,
}

impl TestBus {
    fn start() -> Option<TestBus> {
        let config = tempfile::tempdir().ok()?;
        let path = config.path().join("bus.conf");
        std::fs::write(
            &path,
            "<busconfig>\n\
             <type>session</type>\n\
             <listen>unix:tmpdir=/tmp</listen>\n\
             <auth>EXTERNAL</auth>\n\
             <policy context=\"default\">\n\
               <allow send_destination=\"*\" eavesdrop=\"true\"/>\n\
               <allow eavesdrop=\"true\"/>\n\
               <allow own=\"*\"/>\n\
             </policy>\n\
             </busconfig>\n",
        )
        .ok()?;
        let daemon =
            std::env::var_os("SHEATH_DBUS_DAEMON").unwrap_or_else(|| OsString::from("dbus-daemon"));
        let mut child = Command::new(daemon)
            .arg(format!("--config-file={}", path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let mut address = String::new();
        BufReader::new(stdout).read_line(&mut address).ok()?;
        let address = address.trim().to_owned();
        (!address.is_empty()).then_some(TestBus {
            child,
            address,
            _config: config,
        })
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn connect(bus: &TestBus) -> Connection {
    async_io::block_on(async {
        Builder::address(bus.address.as_str())
            .expect("a private bus address")
            .build()
            .await
            .expect("a connection to the private bus")
    })
}

fn serve(connection: &Connection, exe: &Path) {
    async_io::block_on(async {
        connection
            .object_server()
            .at(
                PATH,
                Backend {
                    exe: exe.to_path_buf(),
                    display_cache: DisplayCache::default(),
                    connection: connection.clone(),
                },
            )
            .await
            .expect("the FileChooser object");
    });
    // The object server's replies and incoming calls run on the connection's own executor;
    // a test that only awaits a reply does not otherwise tick it.
    let connection = connection.clone();
    std::thread::spawn(move || {
        async_io::block_on(async move {
            loop {
                // `tick` sleeps until there is a task to run, so this is a driver, not a spin.
                connection.executor().tick().await;
            }
        });
    });
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).unwrap();
    path
}

fn handle(name: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!(
        "/org/freedesktop/portal/desktop/request/test/{name}"
    ))
    .unwrap()
}

fn filter_value(label: &str, rows: &[(u32, &str)]) -> (String, Vec<(u32, String)>) {
    (
        label.to_owned(),
        rows.iter()
            .map(|(kind, glob)| (*kind, (*glob).to_owned()))
            .collect(),
    )
}

fn call(
    connection: &Connection,
    handle: &OwnedObjectPath,
    method: &str,
    options: HashMap<String, OwnedValue>,
) -> (u32, HashMap<String, OwnedValue>) {
    let destination = connection.unique_name().unwrap().to_string();
    let reply = async_io::block_on(connection.call_method(
        Some(destination.as_str()),
        PATH,
        Some(INTERFACE),
        method,
        &(handle.clone(), "test.app", "", "A test dialog", options),
    ))
    .unwrap();
    reply.body().deserialize().unwrap()
}

#[test]
fn closing_a_waiting_picker_kills_it() {
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let picker = script(dir.path(), "sleep.sh", "#!/bin/sh\nexec sleep 5\n");
    let child = super::session::spawn(&picker, &[], &DisplayCache::default()).unwrap();
    let close = Arc::new(RequestControl::new(child));
    let signal = close.clone();
    let closer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        signal.close();
    });
    let at = Instant::now();
    let status = async_io::block_on(close.wait_for_exit());
    closer.join().unwrap();
    assert_eq!(status, None, "the killed picker carries no exit code");
    assert!(close.is_closed());
    assert!(
        at.elapsed() < Duration::from_secs(2),
        "Close stops the wait promptly"
    );
}

#[test]
fn closing_a_picker_kills_it_without_a_waiter() {
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let picker = script(dir.path(), "sleep.sh", "#!/bin/sh\nexec sleep 5\n");
    let child = super::session::spawn(&picker, &[], &DisplayCache::default()).unwrap();
    let mut control = RequestControl::new(child);
    control.close();
    let child = control.child.get_mut().unwrap().as_mut().unwrap();
    let at = Instant::now();
    let status = loop {
        if let Some(status) = child.try_status().unwrap() {
            break status;
        }
        assert!(
            at.elapsed() < Duration::from_secs(2),
            "Close kills the picker without a waiter"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        status.code(),
        None,
        "the killed picker carries no exit code"
    );
}

#[test]
fn a_runtime_folder_without_a_compositor_names_no_display() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("wayland-0.lock"), b"").unwrap();
    assert_eq!(
        pick_display(dir.path()),
        None,
        "a lock file is not a socket"
    );
}

#[test]
fn the_compositor_socket_in_the_runtime_folder_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let _listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
    assert_eq!(pick_display(dir.path()), Some(OsString::from("wayland-1")));
}

#[test]
fn a_cached_display_is_reused_while_it_is_still_listening() {
    let dir = tempfile::tempdir().unwrap();
    let _listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
    let cache = DisplayCache::default();
    assert_eq!(
        cached_display(dir.path(), &cache),
        Some(OsString::from("wayland-1"))
    );
    let _earlier = UnixListener::bind(dir.path().join("wayland-0")).unwrap();
    assert_eq!(
        cached_display(dir.path(), &cache),
        Some(OsString::from("wayland-1")),
        "a still-listening cached socket is reused without rescanning the runtime folder"
    );
    let other = tempfile::tempdir().unwrap();
    let _other_listener = UnixListener::bind(other.path().join("wayland-7")).unwrap();
    assert_eq!(
        cached_display(other.path(), &cache),
        Some(OsString::from("wayland-7")),
        "a socket cached from another runtime folder is never trusted there"
    );
}

#[test]
fn a_display_whose_compositor_went_away_is_rescanned_for() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
    let cache = DisplayCache::default();
    assert_eq!(
        cached_display(dir.path(), &cache),
        Some(OsString::from("wayland-1"))
    );
    drop(listener);
    let _replacement = UnixListener::bind(dir.path().join("wayland-2")).unwrap();
    assert_eq!(
        cached_display(dir.path(), &cache),
        Some(OsString::from("wayland-2")),
        "a cached socket nothing listens on is rescanned, not named again"
    );
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_portal_display_resolution() {
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    for i in 0..40 {
        std::fs::write(dir.path().join(format!("service-{i}.sock")), b"").unwrap();
    }
    std::fs::write(dir.path().join("wayland-0.lock"), b"").unwrap();
    for i in 1..50 {
        std::fs::write(dir.path().join(format!("wayland-{i}")), b"").unwrap();
    }
    let listener = UnixListener::bind(dir.path().join("wayland-99")).unwrap();
    // Draining accepted connections keeps the listen backlog from filling over 2,000 probes.
    std::thread::spawn(move || while listener.accept().is_ok() {});
    let cache = DisplayCache::default();
    let resolve = |cache: &DisplayCache| cached_display(dir.path(), cache);
    assert_eq!(
        resolve(&cache),
        Some(OsString::from("wayland-99")),
        "the listening compositor behind the stale sockets is the display"
    );
    let probe = |cache: &DisplayCache| {
        let mut found = 0usize;
        for _ in 0..2_000 {
            if resolve(cache).is_some() {
                found += 1;
            }
        }
        found
    };
    assert_eq!(
        probe(&cache),
        2_000,
        "every resolution names the compositor"
    );
    for _ in 0..2 {
        std::hint::black_box(probe(&cache));
    }
    let mut samples = Vec::new();
    for _ in 0..5 {
        let at = Instant::now();
        std::hint::black_box(probe(&cache));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "portal display resolution, 2,000 calls over 49 stale + 1 listening wayland-* sockets: median {:.3} ms, p95 {:.3} ms",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize]
    );
}

#[test]
fn the_results_carry_the_chosen_paths_as_file_uris() {
    let chosen = results(&[PathBuf::from("/tmp/a b.txt")], None, &[]);
    let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
    assert_eq!(uris, ["file:///tmp/a%20b.txt"]);
    assert!(
        results(&[], None, &[]).is_empty(),
        "a cancel carries no results"
    );
}

#[test]
fn save_files_results_carry_every_name_in_the_chosen_folder() {
    let chosen = results(
        &[
            PathBuf::from("/tmp/out/a.txt"),
            PathBuf::from("/tmp/out/b c.txt"),
        ],
        None,
        &[],
    );
    let uris: Vec<String> = Vec::<String>::try_from(chosen["uris"].clone()).unwrap();
    assert_eq!(uris, ["file:///tmp/out/a.txt", "file:///tmp/out/b%20c.txt"]);
}

#[test]
fn a_request_is_modal_and_names_no_current_file_unless_it_says_so() {
    let mut options = HashMap::new();
    let read = read_options(&options);
    assert!(
        !read.non_modal,
        "a request that says nothing about modality is modal"
    );
    assert!(read.current_file.is_none());
    assert!(read.choices.is_empty(), "and names no choices");

    options.insert(
        "modal".to_owned(),
        OwnedValue::try_from(Value::Bool(false)).unwrap(),
    );
    options.insert(
        "current_file".to_owned(),
        OwnedValue::try_from(Value::Array(Array::from(b"/tmp/report.pdf\0".to_vec()))).unwrap(),
    );
    let read = read_options(&options);
    assert!(
        read.non_modal,
        "the frontend asked for a dialog that lets go"
    );
    assert_eq!(
        read.current_file,
        Some(PathBuf::from("/tmp/report.pdf")),
        "the path's own bytes, without the NUL"
    );
}

#[test]
fn a_requests_choices_keep_their_labels_values_and_start() {
    let mut options = HashMap::new();
    options.insert(
        "choices".to_owned(),
        OwnedValue::try_from(Value::Array(Array::from(vec![
            (
                "encoding".to_owned(),
                "Encoding".to_owned(),
                vec![
                    ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                    ("latin1".to_owned(), "Western".to_owned()),
                ],
                "latin1".to_owned(),
            ),
            (
                "reencode".to_owned(),
                "Reencode".to_owned(),
                Vec::<(String, String)>::new(),
                "false".to_owned(),
            ),
        ])))
        .unwrap(),
    );
    let read = read_options(&options);
    assert_eq!(
        read.choices,
        [
            spec::Choice {
                id: "encoding".to_owned(),
                label: "Encoding".to_owned(),
                values: vec![
                    ("utf8".to_owned(), "Unicode (UTF-8)".to_owned()),
                    ("latin1".to_owned(), "Western".to_owned()),
                ],
                selected: "latin1".to_owned(),
            },
            spec::Choice {
                id: "reencode".to_owned(),
                label: "Reencode".to_owned(),
                values: Vec::new(),
                selected: "false".to_owned(),
            },
        ],
        "the frontend's controls reach the dialog as they were sent"
    );
}

#[test]
fn a_choice_is_answered_with_its_id_and_the_value_it_holds() {
    let chosen = results(
        &[PathBuf::from("/tmp/a.txt")],
        None,
        &[
            ("encoding".to_owned(), "utf8".to_owned()),
            ("a b".to_owned(), "true".to_owned()),
        ],
    );
    let choices: Vec<(String, String)> =
        Vec::<(String, String)>::try_from(chosen["choices"].clone()).unwrap();
    assert_eq!(
        choices,
        [
            ("encoding".to_owned(), "utf8".to_owned()),
            ("a b".to_owned(), "true".to_owned()),
        ],
        "the protocol's a(ss) of ids and selected values"
    );
}

#[test]
fn a_current_filter_sent_without_a_filters_list_is_the_answer() {
    let filter = filter_value("Docs", &[(0, "*.pdf")]);
    let mut options = HashMap::new();
    options.insert(
        "current_filter".to_owned(),
        OwnedValue::try_from(Value::Structure(Structure::from(filter.clone()))).unwrap(),
    );
    let reported = frontend_filter(&options, 0).expect("the filter the frontend named");
    let reported: (String, Vec<(u32, String)>) = reported.try_into().unwrap();
    assert_eq!(reported, filter);
    assert!(
        frontend_filter(&options, 1).is_none(),
        "the request offered no second filter"
    );
}

#[test]
fn a_nested_compositor_is_no_display_for_an_x11_session() {
    use std::ffi::OsStr;

    assert!(
        wayland_session(Some(OsStr::new("wayland")), None),
        "a Wayland session that lost its variable still looks for its compositor"
    );
    assert!(
        wayland_session(None, None),
        "both variables gone is the Wayland session whose socket is worth finding"
    );
    assert!(
        !wayland_session(Some(OsStr::new("x11")), Some(OsStr::new(":0"))),
        "an X11 session's runtime folder can hold a nested compositor's socket"
    );
    assert!(
        !wayland_session(None, Some(OsStr::new(":0"))),
        "a DISPLAY without logind's word is an X11 session too"
    );
    assert!(
        wayland_session(None, Some(OsStr::new(""))),
        "an empty DISPLAY names no X server"
    );
    assert!(
        wayland_session(Some(OsStr::new("")), None),
        "an empty session type is as unset as a missing one"
    );
}
