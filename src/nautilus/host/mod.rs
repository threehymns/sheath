#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::Waker;

#[cfg(not(target_arch = "wasm32"))]
use super::parse::decode_text;
use super::parse::encode;
#[cfg(not(target_arch = "wasm32"))]
use super::paths::python;
use super::paths::{dirs, python_extensions, supported};

mod process;
mod requests;
#[cfg(not(target_arch = "wasm32"))]
use process::joined;
use process::{HostLines, HostProcess, HostShared, RetiredChild, TIMED_OUT, send};

/// The extension host. It is Python because the extensions it loads are Python: it has to
/// import their modules and hand them the Nautilus objects their menu providers expect.
#[cfg(not(target_arch = "wasm32"))]
const HOST: &str = concat!(
    include_str!("../host.py"),
    "\n",
    include_str!("../host_loading.py"),
    "\n",
    include_str!("../host_protocol.py"),
);

/// How long one request may take before the host is killed. A menu provider that hangs would
/// hang GNOME Files too, but a file manager's menu should not wait on a buggy extension.
const TIMEOUT: Duration = Duration::from_secs(3);

/// How often the frame poll rechecks whether the host needs starting, so an idle or
/// extensionless setup does not scan the extension folders every frame.
const START_INTERVAL: Duration = Duration::from_secs(1);

/// How many timed-out hosts may keep unfinished callbacks before a new host is refused.
/// One successor still restores service after a timeout; repeated hangs stop piling up.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RETIRED: usize = 2;

/// The error a request reports when timed-out hosts still hold unfinished work.
pub(super) const RETIRED_BUSY: &str = "A Nautilus extension action that timed out is still running. Wait for it to finish, or turn the setting off and on to stop it.";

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
    retired: Arc<Mutex<Vec<Arc<RetiredChild>>>>,
}

impl Host {
    pub(super) fn new(dirs: Vec<PathBuf>) -> Host {
        Host {
            dirs,
            process: Mutex::new(HostProcess::default()),
            requests: Mutex::new(()),
            wake: Mutex::new(None),
            generation: AtomicU64::new(0),
            shared: Arc::new(HostShared::new()),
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
        let exited = match process.child.as_mut() {
            None => false,
            Some(child) => match child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(_)) | Err(_) => true,
            },
        };
        if exited {
            process.child = None;
            process.stdin = None;
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        let result: Result<(), String> = (|| {
            if python_extensions(&self.dirs).is_empty() {
                return Ok(());
            }
            if self.retired.lock().unwrap().len() >= MAX_RETIRED {
                return Err(RETIRED_BUSY.into());
            }
            let dirs = joined(&self.dirs)?;
            let Some(python) = python() else {
                return Err("Nautilus extensions need python3 on the PATH.".into());
            };
            process.lines = Arc::new(HostLines::new());
            let mut command = Command::new(python);
            command
                // Isolated mode keeps the launch folder and PYTHONPATH off startup's import
                // path; -X utf8 forces UTF-8 mode after -I ignores PYTHON* variables.
                .arg("-I")
                .arg("-X")
                .arg("utf8")
                .arg("-c")
                .arg(HOST)
                .arg("serve")
                .env("SHEATH_NAUTILUS_DIRS", dirs)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = command
                .spawn()
                .map_err(|err| format!("Couldn’t start python3: {err}"))?;
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Couldn’t read python3’s answer.".into());
            };
            let Some(stdin) = child.stdin.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Couldn’t talk to python3.".into());
            };
            let lines = process.lines.clone();
            let shared = self.shared.clone();
            let wake = self.wake.lock().unwrap().clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if line.trim() == "ready" {
                        lines.mark_loaded();
                    } else if line.trim() == "updated" {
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
                        lines.push(line);
                    }
                }
                lines.close();
            });
            process.child = Some(child);
            process.stdin = Some(stdin);
            Ok(())
        })();
        drop(process);
        if exited {
            self.wake();
        }
        result
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&self, _expected: Option<u64>) -> Result<(), String> {
        Ok(())
    }

    pub fn stop(&self) {
        let mut process = self.process.lock().unwrap();
        self.generation.fetch_add(1, Ordering::SeqCst);
        process.stop();
        let retired: Vec<_> = self.retired.lock().unwrap().drain(..).collect();
        for slot in retired {
            let child = slot.child.lock().unwrap().take();
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Abandons the running host without killing a callback it already started. Closing stdin
    /// lets the Python host exit once that callback finishes; a host that never reported it
    /// finished loading cannot have accepted a callback, so it is killed instead.
    fn abandon_process(&self, process: &mut HostProcess) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let loaded = process.lines.is_loaded();
        if let Some(mut child) = process.abandon() {
            if !loaded {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            let slot = Arc::new(RetiredChild {
                child: Mutex::new(Some(child)),
            });
            self.retired.lock().unwrap().push(slot.clone());
            let retired = self.retired.clone();
            std::thread::spawn(move || {
                loop {
                    {
                        let mut child = slot.child.lock().unwrap();
                        match child.as_mut() {
                            None => return,
                            Some(process) => match process.try_wait() {
                                Ok(None) => {}
                                Ok(Some(_)) | Err(_) => {
                                    *child = None;
                                    break;
                                }
                            },
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                retired
                    .lock()
                    .unwrap()
                    .retain(|other| !Arc::ptr_eq(other, &slot));
            });
        }
    }

    /// Abandons the process for one host generation, if the request's generation is current,
    /// the lines are still this host's, and a live child remains. Cleanup after stop must not
    /// advance the generation or disturb newly scheduled work.
    fn abandon_lines(&self, lines: &Arc<HostLines>, generation: u64) {
        let mut wake = false;
        {
            let mut process = self.process.lock().unwrap();
            if self.generation() == generation && Arc::ptr_eq(&process.lines, lines) {
                let live = process
                    .child
                    .as_mut()
                    .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()));
                if live {
                    self.abandon_process(&mut process);
                } else if process.child.is_some() {
                    process.stop();
                    self.generation.fetch_add(1, Ordering::SeqCst);
                    wake = true;
                }
            }
        }
        if wake {
            self.wake();
        }
    }

    /// Sends one request bound to the host generation the caller saw when it scheduled the
    /// work, so work queued behind a stop cannot start a replacement host. The tokens are
    /// percent-encoded so a path with a tab or a newline cannot forge a field. A listing whose
    /// cancel flag is set before it reaches the host is dropped without starting or writing.
    fn request_at(
        &self,
        mode: &str,
        args: &[Vec<u8>],
        generation: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, String> {
        if self.generation() != generation {
            return Err("The Nautilus extension host stopped.".into());
        }
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(String::new());
        }
        self.send_request(mode, args, generation, cancel)
    }

    fn send_request(
        &self,
        mode: &str,
        args: &[Vec<u8>],
        generation: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, String> {
        let _serial = self.requests.lock().unwrap();
        if cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
            return Ok(String::new());
        }
        self.start(Some(generation))?;
        if cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
            return Ok(String::new());
        }
        let mut line = String::from(mode);
        for arg in args {
            line.push('\t');
            line.push_str(&encode(arg));
        }
        line.push('\n');
        let deadline = Instant::now() + TIMEOUT;
        let (mut stdin, lines) = {
            let mut process = self.process.lock().unwrap();
            if self.generation() != generation {
                return Err("The Nautilus extension host stopped.".into());
            }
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
                    let live = process
                        .child
                        .as_mut()
                        .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()));
                    if timed_out {
                        if self.generation() == generation && live {
                            self.abandon_process(&mut process);
                        }
                    } else {
                        process.stop();
                        if self.generation() == generation {
                            self.generation.fetch_add(1, Ordering::SeqCst);
                            drop(process);
                            self.wake();
                        }
                    }
                    return Err(if timed_out {
                        TIMED_OUT.into()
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
                    self.abandon_lines(&lines, generation);
                    return Err(err);
                }
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}
