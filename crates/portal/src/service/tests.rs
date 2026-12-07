use super::session::{pick_display, wayland_session};
use super::*;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};
use zbus::Connection;
use zbus::zvariant::Structure;

/// A session bus for one test, so no running desktop is needed.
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

/// A portal file filter, `(s a(us))`, as the frontend sends it.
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
    let reported = raw_filter(&options, 0).expect("the filter the frontend named");
    let reported: (String, Vec<(u32, String)>) = reported.try_into().unwrap();
    assert_eq!(reported, filter);
    assert!(
        raw_filter(&options, 1).is_none(),
        "the request offered no second filter"
    );
}

#[test]
fn the_portal_contract_round_trips_over_a_session_bus() {
    let Some(bus) = TestBus::start() else {
        eprintln!("skipping: no dbus-daemon (set SHEATH_DBUS_DAEMON to one)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();

    // An ordinary OpenFile answers the picker's chosen path.
    {
        let picker = script(
            dir.path(),
            "open.sh",
            "#!/bin/sh\nprintf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let (response, results) = call(&connection, &handle("open"), "OpenFile", HashMap::new());
        assert_eq!(response, spec::CHOSE);
        let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/chosen.txt"]);
    }

    // Close cancels the pending dialog and leaves no results behind.
    {
        let picker = script(dir.path(), "close.sh", "#!/bin/sh\nexec sleep 30\n");
        let connection = connect(&bus);
        serve(&connection, &picker);
        let handle = handle("close");
        let destination = connection.unique_name().unwrap().to_string();
        let body = (
            handle.clone(),
            "test.app",
            "",
            "A test dialog",
            HashMap::<String, OwnedValue>::new(),
        );
        let call = connection.call_method(
            Some(destination.as_str()),
            PATH,
            Some(INTERFACE),
            "OpenFile",
            &body,
        );
        let close = async {
            async_io::Timer::after(Duration::from_millis(250)).await;
            connection
                .call_method(
                    Some(destination.as_str()),
                    handle.clone(),
                    Some("org.freedesktop.impl.portal.Request"),
                    "Close",
                    &(),
                )
                .await
        };
        let (reply, closed) = async_io::block_on(futures_util::future::join(call, close));
        let reply = reply.unwrap();
        closed.unwrap();
        let (response, results): (u32, HashMap<String, OwnedValue>) =
            reply.body().deserialize().unwrap();
        assert_eq!(response, spec::CANCELLED);
        assert!(results.is_empty());
    }

    // The filter the picker settled on comes back as the filter the app sent, not the
    // picker's widened copy of it.
    {
        let picker = script(
            dir.path(),
            "filter.sh",
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
               case \"$arg\" in\n\
                 --filter-out=*) printf '1' > \"${arg#--filter-out=}\" ;;\n\
               esac\n\
             done\n\
             printf '/tmp/chosen.png\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "filters".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![
                filter_value("Images", &[(0, "*.png")]),
                filter_value("Docs", &[(0, "*.pdf")]),
            ])))
            .unwrap(),
        );
        options.insert(
            "current_filter".to_owned(),
            OwnedValue::try_from(Value::Structure(Structure::from(filter_value(
                "Docs",
                &[(0, "*.pdf")],
            ))))
            .unwrap(),
        );
        let (response, results) = call(&connection, &handle("filter"), "SaveFile", options);
        assert_eq!(response, spec::CHOSE);
        let chosen: (String, Vec<(u32, String)>) =
            <(String, Vec<(u32, String)>)>::try_from(results["current_filter"].clone()).unwrap();
        assert_eq!(chosen.0, "Docs");
        assert_eq!(chosen.1, vec![(0, "*.pdf".to_owned())]);
    }

    // A `current_filter` sent without a `filters` list is the one filter the request offers,
    // and the answer names that filter as the frontend sent it.
    {
        let picker = script(
            dir.path(),
            "lone-filter.sh",
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
               case \"$arg\" in\n\
                 --filter-out=*) printf '0' > \"${arg#--filter-out=}\" ;;\n\
               esac\n\
             done\n\
             printf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "current_filter".to_owned(),
            OwnedValue::try_from(Value::Structure(Structure::from(filter_value(
                "Docs",
                &[(1, "application/pdf")],
            ))))
            .unwrap(),
        );
        let (response, results) = call(&connection, &handle("lone_filter"), "SaveFile", options);
        assert_eq!(response, spec::CHOSE);
        let chosen: (String, Vec<(u32, String)>) =
            <(String, Vec<(u32, String)>)>::try_from(results["current_filter"].clone()).unwrap();
        assert_eq!(
            chosen,
            filter_value("Docs", &[(1, "application/pdf")]),
            "the answer keeps the MIME row the frontend sent, not the picker's globs"
        );
    }

    // A request's choices come back as the protocol's pairs: one id and one selected value
    // for every control the frontend offered.
    {
        let picker = script(
            dir.path(),
            "choices.sh",
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
               case \"$arg\" in\n\
                 --filter-out=*) printf 'filter 2\\nchoice encoding\\tutf8\\nchoice reencode\\ttrue\\n' > \"${arg#--filter-out=}\" ;;\n\
               esac\n\
             done\n\
             printf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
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
        let (response, results) = call(&connection, &handle("choices"), "OpenFile", options);
        assert_eq!(response, spec::CHOSE);
        let choices: Vec<(String, String)> =
            Vec::<(String, String)>::try_from(results["choices"].clone()).unwrap();
        assert_eq!(
            choices,
            [
                ("encoding".to_owned(), "utf8".to_owned()),
                ("reencode".to_owned(), "true".to_owned()),
            ],
            "the values the dialog was left holding, by the ids the request named"
        );
    }

    // A SaveFiles request the user cancels answers cancelled, not failed for the folder it
    // never chose.
    {
        let picker = script(dir.path(), "savefiles-cancel.sh", "#!/bin/sh\nexit 1\n");
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "files".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![b"a.txt\0".to_vec()]))).unwrap(),
        );
        let (response, results) = call(
            &connection,
            &handle("savefiles_cancel"),
            "SaveFiles",
            options,
        );
        assert_eq!(response, spec::CANCELLED);
        assert!(results.is_empty());
    }

    // SaveFiles joins each NUL-terminated name onto the chosen folder and numbers a name
    // that is already there rather than overwriting it.
    {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.txt"), b"already here").unwrap();
        let picker = script(
            dir.path(),
            "savefiles.sh",
            &format!("#!/bin/sh\nprintf '%s\\0' '{}'\n", folder.path().display()),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "files".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![
                b"a.txt\0".to_vec(),
                b"b.txt\0".to_vec(),
            ])))
            .unwrap(),
        );
        let (response, results) = call(&connection, &handle("savefiles"), "SaveFiles", options);
        assert_eq!(response, spec::CHOSE);
        let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
        assert_eq!(
            uris,
            [
                spec::file_uri(&folder.path().join("a (1).txt")),
                spec::file_uri(&folder.path().join("b.txt")),
            ],
            "the existing name is numbered, not overwritten"
        );
    }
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
}
