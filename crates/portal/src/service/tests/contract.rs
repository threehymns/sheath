use super::super::{INTERFACE, NAME, PATH};
use super::{TestBus, call, connect, filter_value, handle, script, serve};
use crate::spec;
use std::collections::HashMap;
use std::time::Duration;
use zbus::Connection;
use zbus::zvariant::{Array, OwnedObjectPath, OwnedValue, Structure, Value};

type ChoiceRow<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)], &'a str);

type OwnedChoiceRow = (String, String, Vec<(String, String)>, String);

fn choices_value(rows: &[ChoiceRow<'_>]) -> OwnedValue {
    let rows: Vec<OwnedChoiceRow> = rows
        .iter()
        .map(|(id, label, values, selected)| {
            (
                (*id).to_owned(),
                (*label).to_owned(),
                values
                    .iter()
                    .map(|(value, text)| ((*value).to_owned(), (*text).to_owned()))
                    .collect(),
                (*selected).to_owned(),
            )
        })
        .collect();
    OwnedValue::try_from(Value::Array(Array::from(rows))).unwrap()
}

fn reporting_script(report: &str, path: &str) -> String {
    format!(
        "#!/bin/sh\n\
         for arg in \"$@\"; do\n\
           case \"$arg\" in\n\
             --filter-out=*) printf '%b' '{report}' > \"${{arg#--filter-out=}}\" ;;\n\
           esac\n\
         done\n\
         printf '%s\\0' '{path}'\n"
    )
}

async fn wait_for_request(connection: &Connection, handle: &OwnedObjectPath) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while connection
        .object_server()
        .interface::<_, super::super::RequestObject>(handle)
        .await
        .is_err()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "request object exported"
        );
        async_io::Timer::after(Duration::from_millis(10)).await;
    }
}

#[test]
fn the_portal_contract_round_trips_over_a_session_bus() {
    let Some(bus) = TestBus::start() else {
        eprintln!("skipping: no dbus-daemon (set SHEATH_DBUS_DAEMON to one)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();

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
            wait_for_request(&connection, &handle).await;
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

    {
        let picker = script(dir.path(), "duplicate.sh", "#!/bin/sh\nexec sleep 5\n");
        let connection = connect(&bus);
        serve(&connection, &picker);
        let handle = handle("duplicate");
        let destination = connection.unique_name().unwrap().to_string();
        let body = (
            handle.clone(),
            "test.app",
            "",
            "A test dialog",
            HashMap::<String, OwnedValue>::new(),
        );
        let first = connection.call_method(
            Some(destination.as_str()),
            PATH,
            Some(INTERFACE),
            "OpenFile",
            &body,
        );
        let second = async {
            wait_for_request(&connection, &handle).await;
            connection
                .call_method(
                    Some(destination.as_str()),
                    PATH,
                    Some(INTERFACE),
                    "OpenFile",
                    &body,
                )
                .await
        };
        let close = async {
            let second = second.await.unwrap();
            let (response, results): (u32, HashMap<String, OwnedValue>) =
                second.body().deserialize().unwrap();
            assert_eq!(response, spec::FAILED, "a duplicate handle is refused");
            assert!(results.is_empty());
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
        let (reply, closed) = async_io::block_on(futures_util::future::join(first, close));
        let reply = reply.unwrap();
        closed.unwrap();
        let (response, results): (u32, HashMap<String, OwnedValue>) =
            reply.body().deserialize().unwrap();
        assert_eq!(response, spec::CANCELLED);
        assert!(results.is_empty());
    }

    {
        let picker = script(
            dir.path(),
            "filter.sh",
            &reporting_script("filter 1\n", "/tmp/chosen.png"),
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

    {
        let picker = script(
            dir.path(),
            "lone-filter.sh",
            &reporting_script("filter 0\n", "/tmp/chosen.txt"),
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

    {
        let picker = script(
            dir.path(),
            "malformed-filters.sh",
            &reporting_script("filter 0\n", "/tmp/chosen.txt"),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "filters".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec!["not a filter".to_owned()])))
                .unwrap(),
        );
        options.insert(
            "current_filter".to_owned(),
            OwnedValue::try_from(Value::Structure(Structure::from(filter_value(
                "Docs",
                &[(1, "application/pdf")],
            ))))
            .unwrap(),
        );
        let (response, results) = call(
            &connection,
            &handle("malformed_filters"),
            "SaveFile",
            options,
        );
        assert_eq!(response, spec::CHOSE);
        let chosen: (String, Vec<(u32, String)>) =
            <(String, Vec<(u32, String)>)>::try_from(results["current_filter"].clone()).unwrap();
        assert_eq!(
            chosen,
            filter_value("Docs", &[(1, "application/pdf")]),
            "malformed filters fall back to current_filter"
        );
    }

    {
        let picker = script(
            dir.path(),
            "choices.sh",
            &reporting_script(
                "filter 2\nchoice encoding\tutf8\nchoice reencode\ttrue\n",
                "/tmp/chosen.txt",
            ),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            choices_value(&[
                (
                    "encoding",
                    "Encoding",
                    &[("utf8", "Unicode (UTF-8)"), ("latin1", "Western")],
                    "latin1",
                ),
                ("reencode", "Reencode", &[], "false"),
            ]),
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

    {
        let picker = script(
            dir.path(),
            "choices-no-report.sh",
            "#!/bin/sh\nprintf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            choices_value(&[(
                "encoding",
                "Encoding",
                &[("utf8", "Unicode (UTF-8)")],
                "utf8",
            )]),
        );
        let (response, results) = call(
            &connection,
            &handle("choices_no_report"),
            "OpenFile",
            options,
        );
        assert_eq!(response, spec::FAILED);
        assert!(
            results.is_empty(),
            "a failure carries no paths, so the frontend cannot take a half answer"
        );
    }

    {
        let picker = script(
            dir.path(),
            "choices-partial.sh",
            &reporting_script("filter 0\nchoice encoding\tutf8\n", "/tmp/chosen.txt"),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            choices_value(&[
                (
                    "encoding",
                    "Encoding",
                    &[("utf8", "Unicode (UTF-8)")],
                    "utf8",
                ),
                ("reencode", "Reencode", &[], "false"),
            ]),
        );
        let (response, results) =
            call(&connection, &handle("choices_partial"), "OpenFile", options);
        assert_eq!(response, spec::FAILED);
        assert!(results.is_empty());
    }

    {
        let picker = script(
            dir.path(),
            "choices-wrong-id.sh",
            &reporting_script("choice other\tutf8\n", "/tmp/chosen.txt"),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            choices_value(&[(
                "encoding",
                "Encoding",
                &[("utf8", "Unicode (UTF-8)")],
                "utf8",
            )]),
        );
        let (response, results) = call(
            &connection,
            &handle("choices_wrong_id"),
            "OpenFile",
            options,
        );
        assert_eq!(response, spec::FAILED);
        assert!(results.is_empty());
    }

    {
        let folder = tempfile::tempdir().unwrap();
        let picker = script(
            dir.path(),
            "choices-savefiles.sh",
            &reporting_script(
                "choice encoding\tutf8\n",
                &folder.path().display().to_string(),
            ),
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "files".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![b"a.txt\0".to_vec()]))).unwrap(),
        );
        options.insert(
            "choices".to_owned(),
            choices_value(&[(
                "encoding",
                "Encoding",
                &[("utf8", "Unicode (UTF-8)")],
                "utf8",
            )]),
        );
        let (response, results) = call(
            &connection,
            &handle("choices_savefiles"),
            "SaveFiles",
            options,
        );
        assert_eq!(response, spec::CHOSE);
        let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
        assert_eq!(uris, [spec::file_uri(&folder.path().join("a.txt"))]);
        let choices: Vec<(String, String)> =
            Vec::<(String, String)>::try_from(results["choices"].clone()).unwrap();
        assert_eq!(choices, [("encoding".to_owned(), "utf8".to_owned())]);
    }

    {
        let picker = script(
            dir.path(),
            "choices-no-file.sh",
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
               case \"$arg\" in\n\
                 --filter-out=*) rm -f \"${arg#--filter-out=}\" ;;\n\
               esac\n\
             done\n\
             printf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "choices".to_owned(),
            choices_value(&[(
                "encoding",
                "Encoding",
                &[("utf8", "Unicode (UTF-8)")],
                "utf8",
            )]),
        );
        let (response, results) =
            call(&connection, &handle("choices_no_file"), "OpenFile", options);
        assert_eq!(response, spec::FAILED);
        assert!(results.is_empty());
    }

    {
        let picker = script(
            dir.path(),
            "filter-no-report.sh",
            "#!/bin/sh\nprintf '/tmp/chosen.txt\\0'\n",
        );
        let connection = connect(&bus);
        serve(&connection, &picker);
        let mut options = HashMap::new();
        options.insert(
            "filters".to_owned(),
            OwnedValue::try_from(Value::Array(Array::from(vec![filter_value(
                "Docs",
                &[(0, "*.pdf")],
            )])))
            .unwrap(),
        );
        let (response, results) = call(
            &connection,
            &handle("filter_no_report"),
            "OpenFile",
            options,
        );
        assert_eq!(response, spec::CHOSE);
        let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
        assert_eq!(uris, ["file:///tmp/chosen.txt"]);
        assert!(
            !results.contains_key("current_filter"),
            "the filter was not reported, so the answer names none"
        );
    }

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
fn a_second_backend_refuses_the_name_and_the_first_exits_when_the_bus_closes() {
    let Some(bus) = TestBus::start() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let picker = script(
        dir.path(),
        "open.sh",
        "#!/bin/sh\nprintf '/tmp/chosen.txt\\0'\n",
    );
    let first = connect(&bus);
    let serving = {
        let connection = first.clone();
        let picker = picker.clone();
        std::thread::spawn(move || async_io::block_on(super::super::serve_on(connection, picker)))
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let owned = async_io::block_on(async {
            zbus::fdo::DBusProxy::new(&first)
                .await
                .unwrap()
                .name_has_owner(NAME.try_into().unwrap())
                .await
                .unwrap()
        });
        if owned {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "first backend owns the name"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let second = connect(&bus);
    let result = async_io::block_on(super::super::serve_on(second, picker));
    assert!(result.is_err(), "second backend refused");
    async_io::block_on(first.close()).unwrap();
    serving.join().unwrap().unwrap();
}
