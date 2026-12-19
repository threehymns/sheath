use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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

mod process;
#[cfg(not(target_arch = "wasm32"))]
use process::joined;
use process::{HostLines, HostProcess, HostShared, RetiredChild, path_bytes, send};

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
            // The protocol and the embedded script are UTF-8; do not let a non-UTF-8 locale
            // or an inherited PYTHONUTF8=0 stop Python from reading them.
            .env("PYTHONUTF8", "1")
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

    /// Abandons the process for one host generation, if it is still the current one. A stale
    /// request from an earlier generation must not disturb the host that replaced it.
    fn abandon_lines(&self, lines: &Arc<HostLines>) {
        let mut process = self.process.lock().unwrap();
        if Arc::ptr_eq(&process.lines, lines) {
            self.abandon_process(&mut process);
        }
    }

    /// Sends one request bound to the host generation the caller saw when it scheduled the
    /// work, so work queued behind a stop cannot start a replacement host. The tokens are
    /// percent-encoded so a path with a tab or a newline cannot forge a field.
    fn request_at(&self, mode: &str, args: &[Vec<u8>], generation: u64) -> Result<String, String> {
        if self.generation() != generation {
            return Err("The Nautilus extension host stopped.".into());
        }
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(String::new());
        }
        self.send_request(mode, args, generation)
    }

    fn send_request(
        &self,
        mode: &str,
        args: &[Vec<u8>],
        generation: u64,
    ) -> Result<String, String> {
        let _serial = self.requests.lock().unwrap();
        self.start(Some(generation))?;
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

    #[cfg(test)]
    pub fn files(&self, paths: &[PathBuf]) -> Result<Vec<Item>, String> {
        self.files_at(paths, self.generation())
    }

    pub(super) fn files_at(&self, paths: &[PathBuf], generation: u64) -> Result<Vec<Item>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = paths
            .iter()
            .map(|path| path_bytes(path))
            .collect::<Vec<_>>();
        Ok(parse(&self.request_at("files", &args, generation)?))
    }

    #[cfg(test)]
    pub fn background(&self, folder: &Path) -> Result<Vec<Item>, String> {
        self.background_at(folder, self.generation())
    }

    pub(super) fn background_at(
        &self,
        folder: &Path,
        generation: u64,
    ) -> Result<Vec<Item>, String> {
        Ok(parse(&self.request_at(
            "background",
            &[path_bytes(folder)],
            generation,
        )?))
    }

    #[cfg(test)]
    pub fn columns(&self) -> Result<Vec<Column>, String> {
        self.columns_at(self.generation())
    }

    pub(super) fn columns_at(&self, generation: u64) -> Result<Vec<Column>, String> {
        Ok(parse_columns(&self.request_at(
            "columns",
            &[],
            generation,
        )?))
    }

    #[cfg(test)]
    pub fn attributes(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
    ) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
        self.attributes_at(attributes, paths, self.generation())
    }

    pub(super) fn attributes_at(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
        generation: u64,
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
        Ok(parse_attributes(&self.request_at(
            "attributes",
            &args,
            generation,
        )?))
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
        let out = match self.send_request("activate", &args, generation) {
            Ok(out) => out,
            Err(err) if err.contains("took too long") => {
                return Err("A Nautilus extension took too long to answer. The action may still be running."
                    .into());
            }
            Err(err) => return Err(err),
        };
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
