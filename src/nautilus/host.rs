use std::collections::{HashMap, VecDeque};
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rune::Waker;

use super::model::{Ask, Column, Item};
#[cfg(not(target_arch = "wasm32"))]
use super::parse::decode_text;
use super::parse::{encode, parse, parse_attributes, parse_columns};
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
/// the same provider instances that produced the items. A request that takes too long abandons
/// that host so a callback it already started can finish; the next request starts a new host.
pub struct Host {
    dirs: Vec<PathBuf>,
    process: Mutex<HostProcess>,
    /// One request at a time, so answers cannot interleave on stdout.
    requests: Mutex<()>,
    wake: Mutex<Option<Waker>>,
    generation: AtomicU64,
    shared: Arc<HostShared>,
    retired: Arc<Mutex<Vec<u32>>>,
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

    /// Lets the process exit after callbacks it already started finish, instead of killing it.
    fn abandon(&mut self) -> Option<Child> {
        let child = self.child.take();
        self.stdin = None;
        self.checked = None;
        self.lines.close();
        child
    }
}

/// Notices and item updates outlive a host restart and an abandoned host's running callback.
struct HostShared {
    notices: Mutex<VecDeque<String>>,
    updated: AtomicBool,
}

/// What the reader thread has seen: answer lines for the request in flight.
struct HostLines {
    queue: Mutex<VecDeque<String>>,
    ready: Condvar,
    closed: AtomicBool,
}

impl HostLines {
    fn new() -> HostLines {
        HostLines {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        }
    }

    fn close(&self) {
        let _queue = self.queue.lock().unwrap();
        self.closed.store(true, Ordering::Release);
        self.ready.notify_all();
    }

    /// Waits for one line of an answer until the deadline, so a hung extension cannot hold a
    /// worker forever.
    fn wait(&self, deadline: Instant) -> Result<String, String> {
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
            generation: AtomicU64::new(0),
            shared: Arc::new(HostShared {
                notices: Mutex::new(VecDeque::new()),
                updated: AtomicBool::new(false),
            }),
            retired: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn shared() -> Arc<Host> {
        Arc::new(Host::new(dirs()))
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.wake.lock().unwrap() = Some(waker);
    }

    /// Wakes the window when a worker has an activation outcome or notice to land.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn wake(&self) {
        if let Some(wake) = self.wake.lock().unwrap().as_ref() {
            wake();
        }
    }

    /// Whether an extension announced new items since the last call.
    pub fn take_update(&self) -> bool {
        self.shared.updated.swap(false, Ordering::Relaxed)
    }

    /// A failed extension action announced after its request answered, if any.
    pub fn take_notice(&self) -> Option<String> {
        self.shared.notices.lock().unwrap().pop_front()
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
        let _ = self.start(None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&self, expected: Option<u64>) -> Result<(), String> {
        if !supported() {
            return Ok(());
        }
        let mut process = self.process.lock().unwrap();
        if expected.is_some_and(|generation| self.generation.load(Ordering::SeqCst) != generation) {
            return Err("The Nautilus extension host stopped.".into());
        }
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
        let shared = self.shared.clone();
        let wake = self.wake.lock().unwrap().clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim() == "updated" {
                    shared.updated.store(true, Ordering::Relaxed);
                    if let Some(wake) = &wake {
                        wake();
                    }
                } else if let Some(notice) = line.strip_prefix("notice\t") {
                    shared
                        .notices
                        .lock()
                        .unwrap()
                        .push_back(decode_text(notice));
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
    fn start(&self, _expected: Option<u64>) -> Result<(), String> {
        Ok(())
    }

    pub fn stop(&self) {
        let mut process = self.process.lock().unwrap();
        self.generation.fetch_add(1, Ordering::SeqCst);
        process.stop();
        let retired: Vec<u32> = self.retired.lock().unwrap().drain(..).collect();
        #[cfg(unix)]
        for pid in retired {
            // SAFETY: pid belongs to an abandoned child of this host that is still unreaped.
            let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
        #[cfg(not(unix))]
        let _ = retired;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Abandons the running host without killing a callback it already started. Closing stdin
    /// lets the Python host exit once that callback finishes.
    fn abandon_process(&self, process: &mut HostProcess) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(mut child) = process.abandon() {
            let pid = child.id();
            self.retired.lock().unwrap().push(pid);
            let retired = self.retired.clone();
            std::thread::spawn(move || {
                let _ = child.wait();
                retired.lock().unwrap().retain(|other| *other != pid);
            });
        }
    }

    /// Abandons the process for one host generation, if it is still the current one. A stale
    /// request from an earlier generation must not disturb the host that replaced it.
    fn abandon_lines(&self, lines: &Arc<HostLines>) {
        let mut process = self.process.lock().unwrap();
        if Arc::ptr_eq(&process.lines, lines) {
            self.abandon_process(&mut process);
        }
    }

    /// Sends one request and waits for the `end` line. The tokens are percent-encoded so a path
    /// with a tab or a newline cannot forge a field.
    fn request(&self, mode: &str, args: &[Vec<u8>]) -> Result<String, String> {
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(String::new());
        }
        self.send_request(mode, args, None)
    }

    fn send_request(
        &self,
        mode: &str,
        args: &[Vec<u8>],
        expected: Option<u64>,
    ) -> Result<String, String> {
        let _serial = self.requests.lock().unwrap();
        self.start(expected)?;
        let mut line = String::from(mode);
        for arg in args {
            line.push('\t');
            line.push_str(&encode(arg));
        }
        line.push('\n');
        let deadline = Instant::now() + TIMEOUT;
        let (mut stdin, lines) = {
            let mut process = self.process.lock().unwrap();
            let lines = process.lines.clone();
            let Some(stdin) = process.stdin.take() else {
                return Err("The Nautilus extension host is not running.".into());
            };
            (stdin, lines)
        };
        let sent = send(&mut stdin, line.as_bytes(), deadline);
        {
            let mut process = self.process.lock().unwrap();
            if !Arc::ptr_eq(&process.lines, &lines) || process.child.is_none() {
                return Err("The Nautilus extension host stopped.".into());
            }
            match sent {
                Ok(()) => process.stdin = Some(stdin),
                Err(err) => {
                    let timed_out = err.kind() == std::io::ErrorKind::TimedOut;
                    if timed_out {
                        self.abandon_process(&mut process);
                    } else {
                        process.stop();
                    }
                    return Err(if timed_out {
                        "A Nautilus extension took too long to answer, so it was stopped.".into()
                    } else {
                        "Couldn’t talk to the Nautilus extension host.".into()
                    });
                }
            }
        }
        let mut out = String::new();
        loop {
            match lines.wait(deadline) {
                Ok(line) if line == "end" => return Ok(out),
                Ok(line) => {
                    out.push_str(&line);
                    out.push('\n');
                }
                Err(err) => {
                    self.abandon_lines(&lines);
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
            .map(|path| path_bytes(path))
            .collect::<Vec<_>>();
        Ok(parse(&self.request("files", &args)?))
    }

    pub fn background(&self, folder: &Path) -> Result<Vec<Item>, String> {
        Ok(parse(&self.request("background", &[path_bytes(folder)])?))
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
        let mut args = vec![attributes.len().to_string().into_bytes()];
        args.extend(
            attributes
                .iter()
                .map(|attribute| attribute.as_bytes().to_vec()),
        );
        args.extend(paths.iter().map(|path| path_bytes(path)));
        Ok(parse_attributes(&self.request("attributes", &args)?))
    }

    /// Runs an extension item's callback in the long-lived host, on the provider instance that
    /// offered it, and reports whether the host accepted the action. Scripts start directly.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn activate(&self, item: &Item, ask: &Ask) -> Result<(), String> {
        let generation = self.generation();
        self.activate_at(item, ask, generation)
    }

    /// Runs a click only while the host generation that offered its item is still current.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn activate_at(
        &self,
        item: &Item,
        ask: &Ask,
        generation: u64,
    ) -> Result<(), String> {
        if !item.children.is_empty() {
            return Ok(());
        }
        if let Some(script) = &item.script {
            return scripts::run(item, script, ask.selected(), ask.folder());
        }
        if !supported() {
            return Err("Nautilus extensions are only available on Linux.".into());
        }
        let mode: &[u8] = match ask {
            Ask::Files { .. } => b"files",
            Ask::Folder(_) => b"background",
        };
        let mut args = vec![
            mode.to_vec(),
            path_bytes(&item.extension),
            item.provider.to_string().into_bytes(),
            item.position.to_string().into_bytes(),
            item.name_bytes.clone(),
            item.token.as_bytes().to_vec(),
        ];
        args.extend(ask.targets().iter().map(|path| path_bytes(path)));
        let out = self.send_request("activate", &args, Some(generation))?;
        if let Some(rest) = out.strip_prefix("fail\t") {
            return Err(decode_text(rest.trim_end_matches('\n')));
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn activate(&self, _item: &Item, _ask: &Ask) -> Result<(), String> {
        Err("A browser tab has no Nautilus extensions.".into())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Sends the request line within the deadline without holding the process lock, so a host that
/// is still loading extensions and not reading stdin yet cannot block the window.
fn send(stdin: &mut ChildStdin, bytes: &[u8], deadline: Instant) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::ErrorKind;
        use std::os::unix::io::AsRawFd;

        let fd = stdin.as_raw_fd();
        // SAFETY: `fd` is a live descriptor owned by `stdin`, and F_GETFL only reads flags.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `flags` are this descriptor's flags with O_NONBLOCK added.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut written = 0;
        let mut result = Ok(());
        while written < bytes.len() {
            match stdin.write(&bytes[written..]) {
                Ok(0) => {
                    result = Err(std::io::Error::new(ErrorKind::WriteZero, "write zero"));
                    break;
                }
                Ok(count) => written += count,
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        result = Err(std::io::Error::new(ErrorKind::TimedOut, "write timed out"));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(err) => {
                    result = Err(err);
                    break;
                }
            }
        }
        // SAFETY: `flags` are the descriptor's original flags, restored before returning it.
        let _ = unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
        if result.is_ok() {
            stdin.flush()?;
        }
        result
    }
    #[cfg(not(unix))]
    {
        let _ = deadline;
        stdin.write_all(bytes)?;
        stdin.flush()
    }
}

/// A path as raw bytes on Unix, so a non-UTF-8 name reaches Python and comes back unchanged.
fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        path.to_string_lossy().into_owned().into_bytes()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn joined(dirs: &[PathBuf]) -> std::ffi::OsString {
    std::env::join_paths(dirs).unwrap_or_default()
}
