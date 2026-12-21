use super::*;

#[test]
fn a_host_stuck_while_loading_is_killed_on_timeout() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    std::fs::write(
        dir.path().join("nautilus-stuck.py"),
        r#"
import os
import time

with open(os.path.join(os.path.dirname(__file__), "pid"), "w") as handle:
    handle.write(str(os.getpid()))
time.sleep(30)
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let error = host.files(std::slice::from_ref(&target)).unwrap_err();
    assert!(error.contains("took too long"), "{error}");
    let pid = std::fs::read_to_string(&pid_file).expect("the host wrote its pid before blocking");
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "the stuck loading host was left running"
    );
}

#[test]
fn a_replaced_host_invalidates_cached_menu_items_until_relisted() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let mut menu = Menu::with(host.clone());
    menu.scripts = None;
    menu.open_files(std::slice::from_ref(&target), dir.path());
    land(&mut menu);
    assert_eq!(menu.items().len(), 1);
    let click = menu
        .click(&menu.items()[0])
        .expect("the drawn item can be clicked");

    host.stop();
    menu.activate(&click).expect("the click is queued");
    let started = std::time::Instant::now();
    let outcome = loop {
        if let Some(result) = menu.land_activation() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the stale activation did not land"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let error = outcome.unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    assert!(
        !dir.path().join("marker").exists(),
        "an item from the stopped host ran anyway"
    );

    menu.open_files(std::slice::from_ref(&target), dir.path());
    assert!(
        menu.items().is_empty(),
        "items from the replaced host are dropped at once"
    );
    land(&mut menu);
    assert_eq!(menu.items().len(), 1);
    let click = menu
        .click(&menu.items()[0])
        .expect("the fresh item can be clicked");
    menu.activate(&click).expect("the fresh item is queued");
    let started = std::time::Instant::now();
    loop {
        if let Some(result) = menu.land_activation() {
            result.expect("the fresh host accepts the action");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the fresh activation did not land"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    await_marker(&dir.path().join("marker"), "Test::hello\n");
}

#[test]
fn columns_and_attributes_reload_after_the_host_is_replaced() {
    if python().is_none() {
        return;
    }
    let dir = info_extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let mut columns = Columns::with(host.clone());
    let mut attributes = Attributes::with(host.clone());
    let state = ["state".to_owned()];
    let paths = std::slice::from_ref(&target);

    columns.preload();
    let started = std::time::Instant::now();
    let result = loop {
        if let Some(result) = columns.land() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the columns did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    result.expect("the host lists the columns");
    assert_eq!(columns.columns().len(), 1);

    attributes.preload(&state, paths, 1);
    let started = std::time::Instant::now();
    let result = loop {
        if let Some(result) = attributes.land() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the attributes did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    result.expect("the host lists the attributes");
    assert_eq!(attributes.get(&target, "state"), "ready");

    host.stop();
    columns.preload();
    assert!(
        columns.columns().is_empty(),
        "columns from the replaced host are dropped"
    );
    attributes.preload(&state, paths, 1);
    assert_eq!(
        attributes.get(&target, "state"),
        "",
        "attributes from the replaced host are dropped"
    );
    let started = std::time::Instant::now();
    let mut columns_back = false;
    let mut attributes_back = false;
    while !(columns_back && attributes_back) {
        if let Some(result) = columns.land() {
            result.expect("the fresh host lists the columns");
            columns_back = true;
        }
        if let Some(result) = attributes.land() {
            result.expect("the fresh host lists the attributes");
            attributes_back = true;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the columns or attributes did not reload"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(columns.columns().len(), 1);
    assert_eq!(attributes.get(&target, "state"), "ready");
}

#[test]
fn replacing_an_exited_child_advances_the_generation_and_rejects_the_old_request() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    std::fs::write(
        dir.path().join("nautilus-exit.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

class Exit(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed == 1:
            with open(os.path.join(os.path.dirname(__file__), "pid"), "w") as handle:
                handle.write(str(os.getpid()))
            threading.Thread(target=self.exit_soon, daemon=True).start()
        return [Nautilus.MenuItem(name="Exit::item", label="Exit")]

    def exit_soon(self):
        time.sleep(0.2)
        os._exit(0)
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    assert_eq!(host.files(std::slice::from_ref(&target)).unwrap().len(), 1);
    let started = std::time::Instant::now();
    while !pid_file.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the host did not list its pid"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let pid = loop {
        let text = std::fs::read_to_string(&pid_file).unwrap_or_default();
        if !text.is_empty() {
            break text;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the host did not list its pid"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap_or("");
        if state == "Z" {
            // The leader can be a zombie for a moment before all its threads finish exiting.
            std::thread::sleep(Duration::from_millis(30));
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the first host did not exit"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let old_generation = host.generation();
    let error = host
        .files_at(std::slice::from_ref(&target), old_generation, None)
        .unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    assert_ne!(host.generation(), old_generation);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1, "the replacement host serves new work");
}

#[test]
fn cleanup_after_stop_does_not_advance_the_generation_or_reject_new_work() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let started_file = dir.path().join("started");
    std::fs::write(
        dir.path().join("nautilus-wait.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

class Wait(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed > 1:
            with open(os.path.join(os.path.dirname(__file__), "started"), "w") as handle:
                handle.write("yes")
            time.sleep(0.8)
        return [Nautilus.MenuItem(name="Wait::item", label="Wait")]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    assert_eq!(host.files(std::slice::from_ref(&target)).unwrap().len(), 1);
    let generation = host.generation();
    let waiting = {
        let host = host.clone();
        let target = target.clone();
        std::thread::spawn(move || host.files_at(&[target], generation, None))
    };
    let started = std::time::Instant::now();
    while !started_file.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the second listing did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    host.stop();
    let stopped_generation = host.generation();
    let fresh = {
        let host = host.clone();
        let target = target.clone();
        std::thread::spawn(move || host.files_at(&[target], stopped_generation, None))
    };
    let error = waiting.join().unwrap().unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    assert_eq!(
        host.generation(),
        stopped_generation,
        "cleanup from the stopped waiter must not advance the generation"
    );
    let items = fresh
        .join()
        .unwrap()
        .expect("work scheduled after stop still starts a host");
    assert_eq!(items.len(), 1);
}

#[test]
fn repeated_timeouts_bound_retired_hosts_and_allow_recovery() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join("release");
    let calls = dir.path().join("calls");
    std::fs::write(
        dir.path().join("nautilus-retire.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Retire(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed > 1:
            time.sleep(30)
        item = Nautilus.MenuItem(name="Retire::item", label="Retire")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        path = os.path.join(here, "calls")
        try:
            with open(path) as handle:
                count = int(handle.read() or "0")
        except OSError:
            count = 0
        with open(path, "w") as handle:
            handle.write(str(count + 1))
        while not os.path.exists(os.path.join(here, "release")):
            time.sleep(0.01)
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let ask = Ask::Files {
        targets: vec![target.clone()],
        folder: dir.path().to_path_buf(),
    };
    for expected in 1..=2 {
        let items = host
            .files(std::slice::from_ref(&target))
            .expect("the host lists its first menu");
        assert_eq!(items.len(), 1);
        host.activate(&items[0], &ask)
            .expect("the host accepts the callback");
        let error = host.files(std::slice::from_ref(&target)).unwrap_err();
        assert!(error.contains("took too long"), "{error}");
        let started = std::time::Instant::now();
        while std::fs::read_to_string(&calls).unwrap_or_default() != expected.to_string() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "the accepted callback did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let busy = host.files(std::slice::from_ref(&target)).unwrap_err();
    assert!(busy.contains("still running"), "{busy}");
    assert_eq!(
        std::fs::read_to_string(&calls).unwrap(),
        "2",
        "no third host starts while two retired hosts still hold callbacks"
    );
    std::fs::write(&release, "").unwrap();
    let started = std::time::Instant::now();
    loop {
        match host.files(std::slice::from_ref(&target)) {
            Ok(items) => {
                assert_eq!(items.len(), 1);
                break;
            }
            Err(error) => {
                assert!(error.contains("still running"), "{error}");
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(3),
                    "the host did not recover after the retired callbacks finished"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
    assert_eq!(std::fs::read_to_string(&calls).unwrap(), "2");
}
