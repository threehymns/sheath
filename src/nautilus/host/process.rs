use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(unix)]
use std::time::Duration;
use std::time::Instant;

/// The error a request reports when the extension host did not answer in time.
pub(super) const TIMED_OUT: &str = "A Nautilus extension took too long to answer. The extension host will be replaced, and an action already running may still finish.";

/// An abandoned child kept reachable for `stop` until it exits on its own. The handle stays
/// unreaped until it is taken under this lock, so a signal can never reach a reused PID.
pub(super) struct RetiredChild {
    pub(super) child: Mutex<Option<Child>>,
}

pub(super) struct HostProcess {
    pub(super) child: Option<Child>,
    pub(super) stdin: Option<ChildStdin>,
    pub(super) lines: Arc<HostLines>,
    pub(super) checked: Option<Instant>,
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
    pub(super) fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stdin = None;
        self.checked = None;
        self.lines.close();
    }

    /// Lets the process exit after callbacks it already started finish, instead of killing it.
    pub(super) fn abandon(&mut self) -> Option<Child> {
        let child = self.child.take();
        self.stdin = None;
        self.checked = None;
        self.lines.close();
        child
    }
}

/// Notices and item updates outlive a host restart and an abandoned host's running callback.
pub(super) struct HostShared {
    pub(super) notices: Mutex<VecDeque<String>>,
    pub(super) updated: AtomicBool,
}

impl HostShared {
    pub(super) fn new() -> HostShared {
        HostShared {
            notices: Mutex::new(VecDeque::new()),
            updated: AtomicBool::new(false),
        }
    }
}

/// What the reader thread has seen: answer lines for the request in flight, and whether the
/// host finished loading its extensions.
pub(super) struct HostLines {
    queue: Mutex<VecDeque<(Instant, String)>>,
    ready: Condvar,
    closed: AtomicBool,
    loaded: AtomicBool,
}

impl HostLines {
    pub(super) fn new() -> HostLines {
        HostLines {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn push(&self, line: String) {
        let at = Instant::now();
        self.queue.lock().unwrap().push_back((at, line));
        self.ready.notify_all();
    }

    pub(super) fn close(&self) {
        let _queue = self.queue.lock().unwrap();
        self.closed.store(true, Ordering::Release);
        self.ready.notify_all();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn mark_loaded(&self) {
        self.loaded.store(true, Ordering::Release);
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    /// Waits for one line of an answer until the deadline, so a hung extension cannot hold a
    /// worker forever.
    pub(super) fn wait(&self, deadline: Instant) -> Result<String, String> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if let Some((at, line)) = queue.pop_front() {
                if at < deadline {
                    return Ok(line);
                }
                return Err(TIMED_OUT.into());
            }
            if self.closed.load(Ordering::Acquire) {
                return Err("The Nautilus extension host stopped.".into());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(TIMED_OUT.into());
            }
            let (next, _) = self
                .ready
                .wait_timeout(queue, deadline - now)
                .expect("the queue lock is not poisoned");
            queue = next;
        }
    }
}

/// Sends the request line within the deadline without holding the process lock, so a host that
/// is still loading extensions and not reading stdin yet cannot block the window.
pub(super) fn send(stdin: &mut ChildStdin, bytes: &[u8], deadline: Instant) -> std::io::Result<()> {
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
pub(super) fn path_bytes(path: &Path) -> Vec<u8> {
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
pub(super) fn joined(dirs: &[PathBuf]) -> Result<String, String> {
    let mut encoded = Vec::with_capacity(dirs.len());
    for dir in dirs {
        let bytes = path_bytes(dir);
        if bytes.contains(&0) {
            return Err(format!(
                "The Nautilus extension folder “{}” cannot be passed to python3.",
                dir.display()
            ));
        }
        if bytes.is_empty() {
            continue;
        }
        encoded.push(super::super::parse::encode(&bytes));
    }
    Ok(encoded.join(":"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_late_answer_is_not_accepted() {
        let lines = HostLines::new();
        let expired = Instant::now() - Duration::from_millis(1);
        lines.push("end".into());
        let error = lines.wait(expired).unwrap_err();
        assert!(error.contains("took too long"), "{error}");
    }

    #[test]
    fn an_answer_queued_before_the_deadline_survives_a_delayed_waiter() {
        let lines = HostLines::new();
        lines.push("end".into());
        let deadline = {
            let queued = lines.queue.lock().unwrap();
            let at = queued.front().unwrap().0;
            at + Duration::from_millis(1)
        };
        std::thread::sleep(Duration::from_millis(20));
        assert!(Instant::now() > deadline, "the deadline has expired");
        assert_eq!(lines.wait(deadline).unwrap(), "end");
    }

    #[test]
    fn extension_dirs_are_encoded_reversibly() {
        let dirs = [PathBuf::from("/data/a:b%c"), PathBuf::from("/data/é")];
        assert_eq!(joined(&dirs).unwrap(), "/data/a%3Ab%25c:/data/%C3%A9");
        assert!(
            joined(&[PathBuf::from("/data/\0")]).is_err(),
            "a NUL path is a configuration error, not an empty list"
        );
    }
}
