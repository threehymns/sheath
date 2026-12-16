use std::collections::{HashMap, VecDeque};
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rune::Waker;

use super::model::{Ask, Column, Item};
use super::parse::{parse, parse_attributes, parse_columns};
#[cfg(not(target_arch = "wasm32"))]
use super::paths::python;
use super::paths::{dirs, python_extensions, supported};
#[cfg(not(target_arch = "wasm32"))]
use super::scripts;

/// The extension host. It is Python because the extensions it loads are Python: it has to
/// import their modules and hand them the Nautilus objects their menu providers expect.
#[cfg(not(target_arch = "wasm32"))]
const HOST: &str = concat!(
    include_str!("host.py"),
    "\n",
    include_str!("host_loading.py"),
    "\n",
    include_str!("host_protocol.py"),
);

/// How long one request may take before the host is killed. A menu provider that hangs would
/// hang GNOME Files too, but a file manager's menu should not wait on a buggy extension.
const TIMEOUT: Duration = Duration::from_secs(3);

/// How often the frame poll rechecks whether the host needs starting, so an idle or
/// extensionless setup does not scan the extension folders every frame.
const START_INTERVAL: Duration = Duration::from_secs(1);

/// The long-lived extension host. It loads the extensions once and answers every listing over
/// stdin, staying alive between them so a timer or monitor can announce `items-updated` from
/// the same provider instances that produced the items. A request that takes too long kills the
/// host; the next request starts it again.
pub struct Host {
    dirs: Vec<PathBuf>,
    process: Mutex<HostProcess>,
    /// One request at a time, so answers cannot interleave on stdout.
    requests: Mutex<()>,
    wake: Mutex<Option<Waker>>,
}

struct HostProcess {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Arc<HostLines>,
    checked: Option<Instant>,
}

impl Default for HostProcess {
    fn default() -> HostProcess {
        HostProcess {
            child: None,
            stdin: None,
            lines: Arc::new(HostLines::new()),
            checked: None,
        }
    }
}

impl HostProcess {
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stdin = None;
        self.checked = None;
        self.lines.close();
    }
}

/// What the reader thread has seen: answer lines for the request in flight, and whether an
/// extension announced new items while nothing was being listed.
struct HostLines {
    queue: Mutex<VecDeque<String>>,
    ready: Condvar,
    closed: AtomicBool,
    updated: AtomicBool,
}

impl HostLines {
    fn new() -> HostLines {
        HostLines {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
            updated: AtomicBool::new(false),
        }
    }

    fn close(&self) {
        let _queue = self.queue.lock().unwrap();
        self.closed.store(true, Ordering::Release);
        self.ready.notify_all();
    }

    /// Waits for one line of an answer, bounded so a hung extension cannot hold a worker forever.
    fn wait(&self) -> Result<String, String> {
        let deadline = Instant::now() + TIMEOUT;
        let mut queue = self.queue.lock().unwrap();
        loop {
            if let Some(line) = queue.pop_front() {
                return Ok(line);
            }
            if self.closed.load(Ordering::Acquire) {
                return Err("The Nautilus extension host stopped.".into());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(
                    "A Nautilus extension took too long to answer, so it was stopped.".into(),
                );
            }
            let (next, _) = self
                .ready
                .wait_timeout(queue, deadline - now)
                .expect("the queue lock is not poisoned");
            queue = next;
        }
    }
}

impl Host {
    pub(super) fn new(dirs: Vec<PathBuf>) -> Host {
        Host {
            dirs,
            process: Mutex::new(HostProcess::default()),
            requests: Mutex::new(()),
            wake: Mutex::new(None),
        }
    }

    pub fn shared() -> Arc<Host> {
        Arc::new(Host::new(dirs()))
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.wake.lock().unwrap() = Some(waker);
    }

    /// Whether an extension announced new items since the last call.
    pub fn take_update(&self) -> bool {
        self.process
            .lock()
            .unwrap()
            .lines
            .updated
            .swap(false, Ordering::Relaxed)
    }

    /// Starts the host when the setting is on. Best effort: the request that needs it reports
    /// the error, and poll also calls this when no menu is open.
    pub fn ensure_started(&self) {
        let mut process = self.process.lock().unwrap();
        if process
            .checked
            .is_some_and(|checked| checked.elapsed() < START_INTERVAL)
        {
            return;
        }
        process.checked = Some(Instant::now());
        drop(process);
        let _ = self.start();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&self) -> Result<(), String> {
        if !supported() {
            return Ok(());
        }
        let mut process = self.process.lock().unwrap();
        if process
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()))
        {
            return Ok(());
        }
        if python_extensions(&self.dirs).is_empty() {
            return Ok(());
        }
        process.child = None;
        process.stdin = None;
        process.lines = Arc::new(HostLines::new());
        let Some(python) = python() else {
            return Err("Nautilus extensions need python3 on the PATH.".into());
        };
        let mut command = Command::new(python);
        command
            .arg("-c")
            .arg(HOST)
            .arg("serve")
            .env("SHEATH_NAUTILUS_DIRS", joined(&self.dirs))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|err| format!("Couldn’t start python3: {err}"))?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return Err("Couldn’t read python3’s answer.".into());
        };
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            return Err("Couldn’t talk to python3.".into());
        };
        let lines = process.lines.clone();
        let wake = self.wake.lock().unwrap().clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim() == "updated" {
                    lines.updated.store(true, Ordering::Relaxed);
                    if let Some(wake) = &wake {
                        wake();
                    }
                } else {
                    lines.queue.lock().unwrap().push_back(line);
                    lines.ready.notify_all();
                }
            }
            lines.close();
        });
        process.child = Some(child);
        process.stdin = Some(stdin);
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn stop(&self) {
        let mut process = self.process.lock().unwrap();
        process.stop();
    }

    /// Stops the process for one host generation, if it is still the current one. A stale
    /// request from an earlier generation must not kill the host that replaced it.
    fn stop_lines(&self, lines: &Arc<HostLines>) {
        let mut process = self.process.lock().unwrap();
        if Arc::ptr_eq(&process.lines, lines) {
            process.stop();
        }
    }

    /// Sends one request and waits for the `end` line. The tokens are percent-encoded so a path
    /// with a tab or a newline cannot forge a field.
    fn request(&self, mode: &str, args: &[String]) -> Result<String, String> {
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(String::new());
        }
        let _serial = self.requests.lock().unwrap();
        self.start()?;
        let mut line = String::from(mode);
        for arg in args {
            line.push('\t');
            line.push_str(&encode(arg));
        }
        line.push('\n');
        let lines = {
            let mut process = self.process.lock().unwrap();
            let lines = process.lines.clone();
            let Some(stdin) = process.stdin.as_mut() else {
                return Err("The Nautilus extension host is not running.".into());
            };
            let failed = stdin
                .write_all(line.as_bytes())
                .and_then(|()| stdin.flush())
                .is_err();
            if failed {
                process.stop();
                return Err("Couldn’t talk to the Nautilus extension host.".into());
            }
            lines
        };
        let mut out = String::new();
        loop {
            match lines.wait() {
                Ok(line) if line == "end" => return Ok(out),
                Ok(line) => {
                    out.push_str(&line);
                    out.push('\n');
                }
                Err(err) => {
                    self.stop_lines(&lines);
                    return Err(err);
                }
            }
        }
    }

    pub fn files(&self, paths: &[PathBuf]) -> Result<Vec<Item>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        Ok(parse(&self.request("files", &args)?))
    }

    pub fn background(&self, folder: &Path) -> Result<Vec<Item>, String> {
        let folder = folder.to_string_lossy().into_owned();
        Ok(parse(&self.request("background", &[folder])?))
    }

    pub fn columns(&self) -> Result<Vec<Column>, String> {
        Ok(parse_columns(&self.request("columns", &[])?))
    }

    pub fn attributes(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
    ) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
        if attributes.is_empty() || paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec![attributes.len().to_string()];
        args.extend(attributes.iter().cloned());
        args.extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
        Ok(parse_attributes(&self.request("attributes", &args)?))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Percent-encodes a token the host decodes with `urllib.parse.unquote`.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'/' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Runs one of an extension's items or one of the user's Scripts. Both are started detached:
/// the callback may open a program, talk to a service, or take longer than a frame, and none
/// of that belongs in the window's process.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn activate_item(item: &Item, ask: &Ask) -> Result<(), String> {
    if !item.children.is_empty() {
        return Ok(());
    }
    if let Some(script) = &item.script {
        return scripts::run(item, script, ask.selected(), ask.folder());
    }
    let Some(python) = python() else {
        return Err("Nautilus extensions need python3 on the PATH.".into());
    };
    let mut command = Command::new(python);
    command.arg("-c").arg(HOST);
    command.args(host_args(item, ask.targets()));
    command.env("SHEATH_NAUTILUS_DIRS", joined(&dirs()));
    rune_tty::spawn_detached(command, &item.label)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn activate_item(_item: &Item, _ask: &Ask) -> Result<(), String> {
    Err("A browser tab has no Nautilus extensions.".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn host_args<'a>(item: &'a Item, targets: &'a [PathBuf]) -> Vec<&'a OsStr> {
    let mut args: Vec<&OsStr> = vec![
        OsStr::new("activate"),
        item.extension.as_os_str(),
        OsStr::new(&item.name),
    ];
    args.extend(targets.iter().map(|path| path.as_os_str()));
    args
}

#[cfg(not(target_arch = "wasm32"))]
fn joined(dirs: &[PathBuf]) -> std::ffi::OsString {
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Asks a one-shot host for a listing and waits a bounded time for its answer. Only the
/// activation test still uses this path; the window talks to its long-lived host instead.
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run(dirs: &[PathBuf], args: &[&OsStr]) -> Result<String, String> {
    let Some(python) = python() else {
        return Err("Nautilus extensions need python3 on the PATH.".into());
    };
    let mut command = Command::new(python);
    command
        .arg("-c")
        .arg(HOST)
        .args(args)
        .env("SHEATH_NAUTILUS_DIRS", joined(dirs))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|err| format!("Couldn’t start python3: {err}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    "A Nautilus extension took too long to answer, so it was stopped.".into(),
                );
            }
            Err(err) => return Err(format!("Couldn’t wait for python3: {err}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("Couldn’t read python3’s answer: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() && stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let line = stderr
            .lines()
            .next()
            .unwrap_or("A Nautilus extension failed.");
        return Err(line.to_owned());
    }
    Ok(stdout)
}
