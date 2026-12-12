//! Exit-poll latency bench for the portal picker wait: a picker script that sleeps past the
//! backoff ceiling (as a human-paced dialog does), then prints its path and exits. The timed
//! region is one `OpenFile` call each; the reported number is the median excess of that call
//! over the picker's own sleep, which is the spawn and reply overhead plus however long the
//! exit waited for the next poll. The sleep varies by a spread of offsets across trials so the
//! exit lands at a different point in the poll interval each time, rather than at one fixed
//! phase the backoff schedule happens to favour.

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
    let picker = script(
        dir.path(),
        "sleepy.sh",
        "#!/bin/sh\nsleep \"${SHEATH_PERF_PICKER_SLEEP:-0.2}\"\nprintf '/tmp/chosen.txt\\0'\n",
    );
    let connection = connect(&bus);
    serve(&connection, &picker);

    // One call, timed from the call to the reply; returns that time minus the picker's sleep.
    let mut run = |trial: usize, sleep_ms: u32| {
        // SAFETY: this ignored bench runs alone by exact name with --test-threads=1. In-process
        // threads exist (the bus executor and the picker's pipe readers), but none reads this
        // variable; only the picker child inherits it at spawn. This follows the manual-bench
        // precedent in src/tests/terminal/perf.rs.
        unsafe {
            std::env::set_var(
                "SHEATH_PERF_PICKER_SLEEP",
                format!("{}.{:03}", sleep_ms / 1000, sleep_ms % 1000),
            );
        }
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

    // Untimed warm-up: the bus, the executor thread and the script have all run once.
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
