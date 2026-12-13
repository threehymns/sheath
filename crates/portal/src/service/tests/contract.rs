//! The portal's contract over a real session bus: a picker script stands in for the dialog, and
//! every answer the frontend reads is the one the protocol promises.

use super::super::{INTERFACE, PATH};
use super::{TestBus, call, connect, filter_value, handle, script, serve};
use crate::spec;
use std::collections::HashMap;
use std::time::Duration;
use zbus::zvariant::{Array, OwnedValue, Structure, Value};

/// The `choices` option as a frontend sends it: each row is an id, a label, a combo's values
/// and the value selected first. No values is the protocol's boolean check button.
fn choices_value(rows: &[(&str, &str, &[(&str, &str)], &str)]) -> OwnedValue {
    let rows: Vec<(String, String, Vec<(String, String)>, String)> = rows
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

/// A picker script that writes `report` to the private report file and prints `path`. `%b`
/// reads a `\n` or `\t` escape too and leaves real characters alone; a report holding a
/// single quote would need a script of its own.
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
            &reporting_script("1", "/tmp/chosen.png"),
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
            &reporting_script("0", "/tmp/chosen.txt"),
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

    // A request that asked for choices cannot succeed without them: a picker that answers a
    // path and leaves the report empty is a failure, not a choice with its values missing.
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

    // A report that lost one of the request's controls is the same omission.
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

    // A report that names a control the request did not ask about is no answer either.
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

    // SaveFiles answers its choices the same way, beside the joined names.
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

    // A report file the picker removed is the same as one it never wrote.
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

    // A request without choices keeps its old answer: a report the picker did not write only
    // leaves out the filter, never the paths.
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

/// A picker that backgrounds a grandchild inheriting stdout, prints its choice and exits at
/// once can leave the output pipe open after it is gone: the reader cannot reach EOF until
/// the grandchild finishes, but the answer remains the child's own choice, come back once
/// the child is reaped and the readers have drained. This pins that behaviour for a wait
/// keyed on the child's exit (a pidfd) rather than on the pipe reaching EOF.
#[test]
fn a_picker_whose_grandchild_holds_stdout_still_answers_with_its_choice() {
    let Some(bus) = TestBus::start() else {
        eprintln!("skipping: no dbus-daemon (set SHEATH_DBUS_DAEMON to one)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let picker = script(
        dir.path(),
        "grandchild.sh",
        "#!/bin/sh\n( sleep 0.5 ) &\nprintf '/tmp/chosen.txt\\0'\n",
    );
    let connection = connect(&bus);
    serve(&connection, &picker);
    let at = std::time::Instant::now();
    let (response, results) = call(
        &connection,
        &handle("grandchild"),
        "OpenFile",
        HashMap::new(),
    );
    assert_eq!(
        response,
        spec::CHOSE,
        "the child's own choice, not the grandchild's delay"
    );
    let uris: Vec<String> = Vec::<String>::try_from(results["uris"].clone()).unwrap();
    assert_eq!(uris, ["file:///tmp/chosen.txt"]);
    assert!(
        at.elapsed() < Duration::from_secs(5),
        "the reply comes back once the child is reaped and the pipes drain, not a hang"
    );
}
