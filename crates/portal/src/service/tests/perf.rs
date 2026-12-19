use super::{TestBus, call, connect, handle, script, serve};
use crate::spec;
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;
use zbus::zvariant::OwnedValue;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_portal_exit_poll() {
    let bus = TestBus::start()
        .expect("perf_portal_exit_poll requires dbus-daemon (set SHEATH_DBUS_DAEMON to one)");
    let dir = tempfile::tempdir().unwrap();
    let sleep_file = dir.path().join("sleep");
    let picker = script(
        dir.path(),
        "sleepy.sh",
        &format!(
            "#!/bin/sh\nsleep \"$(cat '{}')\"\nprintf '/tmp/chosen.txt\\0'\n",
            sleep_file.display()
        ),
    );
    let connection = connect(&bus);
    serve(&connection, &picker);

    let run = |trial: usize, sleep_ms: u32| {
        std::fs::write(
            &sleep_file,
            format!("{}.{:03}", sleep_ms / 1000, sleep_ms % 1000),
        )
        .unwrap();
        let at = Instant::now();
        let (response, results) = call(
            &connection,
            &handle(&format!("perf_exit_{trial}")),
            "OpenFile",
            HashMap::<String, OwnedValue>::new(),
        );
        assert_eq!(response, spec::CHOSE, "trial {trial}: the picker chose");
        let uris: Vec<String> = Vec::<String>::try_from(
            results
                .get("uris")
                .unwrap_or_else(|| panic!("trial {trial}: the reply carries uris"))
                .clone(),
        )
        .unwrap_or_else(|error| panic!("trial {trial}: uris are strings: {error}"));
        assert_eq!(
            uris,
            ["file:///tmp/chosen.txt"],
            "trial {trial}: the reply carries the picker's path"
        );
        black_box(results.len());
        at.elapsed().as_secs_f64() * 1e3 - f64::from(sleep_ms)
    };

    for trial in 0..2 {
        black_box(run(trial, 200));
    }

    let mut excess: Vec<f64> = (0..15)
        .map(|trial| run(trial + 2, 200 + (trial as u32 * 37) % 50))
        .collect();
    excess.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = excess[excess.len() / 2];
    eprintln!(
        "perf_portal_exit_poll: median excess {median:.2} ms over {} trials, samples {excess:?}",
        excess.len()
    );
}
