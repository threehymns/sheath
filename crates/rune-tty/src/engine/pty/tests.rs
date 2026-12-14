//! The PTY's own tests: the shell the pane picks on each platform, the integration scripts it
//! hands that shell, and the queue the reader thread fills.

use super::*;

/// The environment the shell would inherit: what the integration has to preserve.
fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |key| {
        pairs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| OsString::from(*value))
    }
}

fn value(integration: &Integration, key: &str) -> Option<OsString> {
    integration
        .env
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value.clone())
}

const RESOURCES: &str = "/usr/share/ghostty";

/// bash is started in POSIX mode so it reads `ENV` instead of its startup files; the script
/// then recreates that sequence itself. `GHOSTTY_BASH_INJECT` is what tells it it was
/// injected, so it knows to leave POSIX mode and restore the user's history file.
#[test]
fn bash_loads_the_script_from_env_in_posix_mode() {
    let integration = integration(Path::new("/bin/bash"), Path::new(RESOURCES), &lookup(&[]))
        .expect("bash has an integration");
    assert_eq!(integration.args, vec!["--posix"]);
    assert_eq!(
        value(&integration, "GHOSTTY_BASH_INJECT").as_deref(),
        Some("1".as_ref())
    );
    assert_eq!(
        value(&integration, "ENV"),
        Some(OsString::from(
            "/usr/share/ghostty/shell-integration/bash/ghostty.bash"
        ))
    );
    assert_eq!(
        value(&integration, "GHOSTTY_BASH_ENV"),
        None,
        "there was no ENV of the user's to preserve"
    );
}

/// An ENV the user already had is handed back to the script, which restores it once it has
/// finished, so the shell after startup sees what it would have seen without the pane.
#[test]
fn bash_hands_the_users_own_env_back_to_the_script() {
    let integration = integration(
        Path::new("/bin/bash"),
        Path::new(RESOURCES),
        &lookup(&[("ENV", "/home/me/.env")]),
    )
    .expect("bash has an integration");
    assert_eq!(
        value(&integration, "GHOSTTY_BASH_ENV"),
        Some(OsString::from("/home/me/.env"))
    );
}

/// zsh reads `$ZDOTDIR/.zshenv` first, so the pane points it at the integration directory and
/// hands the user's own directory back for the script to restore.
#[test]
fn zsh_points_zdotdir_at_the_scripts() {
    let integration = integration(
        Path::new("/usr/bin/zsh"),
        Path::new(RESOURCES),
        &lookup(&[("ZDOTDIR", "/home/me/.config/zsh")]),
    )
    .expect("zsh has an integration");
    assert!(integration.args.is_empty(), "zsh needs no arguments");
    assert_eq!(
        value(&integration, "ZDOTDIR"),
        Some(OsString::from("/usr/share/ghostty/shell-integration/zsh"))
    );
    assert_eq!(
        value(&integration, "GHOSTTY_ZSH_ZDOTDIR"),
        Some(OsString::from("/home/me/.config/zsh"))
    );
}

/// fish and elvish read vendor directories from XDG_DATA_DIRS; the script takes the pane's
/// directory back out of it once it has loaded, and the rest of the list is untouched.
#[test]
fn fish_prepends_the_vendor_directory_to_xdg_data_dirs() {
    let integration = integration(
        Path::new("/usr/bin/fish"),
        Path::new(RESOURCES),
        &lookup(&[("XDG_DATA_DIRS", "/home/me/.local/share")]),
    )
    .expect("fish has an integration");
    assert!(integration.args.is_empty());
    assert_eq!(
        value(&integration, "XDG_DATA_DIRS"),
        Some(OsString::from("/usr/share/ghostty:/home/me/.local/share"))
    );
    assert_eq!(
        value(&integration, "GHOSTTY_SHELL_INTEGRATION_XDG_DIR"),
        Some(OsString::from(RESOURCES)),
        "the script needs to know which entry to remove again"
    );
}

/// A shell without a script is started exactly as it would have been.
#[test]
fn a_shell_without_a_script_is_started_untouched() {
    for shell in ["/bin/sh", "/bin/dash", "/bin/ksh", "/usr/bin/nu"] {
        assert!(
            integration(Path::new(shell), Path::new(RESOURCES), &lookup(&[])).is_none(),
            "{shell} has no integration script"
        );
    }
}

/// A Windows pane starts a shell Windows has: `/bin/sh`, the Unix fallback, is not a program
/// there, and naming it left the pane on "Starting the shell…" forever.
#[test]
fn windows_starts_powershell_and_falls_back_to_the_command_processor() {
    let none = |_: &str| None;
    assert_eq!(
        shell(true, &none, &|_| false, &|program| program == "pwsh.exe"),
        OsString::from("pwsh.exe"),
        "PowerShell 7 first"
    );
    assert_eq!(
        shell(true, &none, &|_| false, &|program| program
            == "powershell.exe"),
        OsString::from("powershell.exe"),
        "then the one Windows ships"
    );
    assert_eq!(
        shell(
            true,
            &|key: &str| {
                (key == "COMSPEC").then(|| OsString::from("C:\\Windows\\System32\\cmd.exe"))
            },
            &|_| false,
            &|_| false
        ),
        OsString::from("C:\\Windows\\System32\\cmd.exe"),
        "no PowerShell: the command processor COMSPEC names"
    );
    assert_eq!(
        shell(true, &none, &|_| false, &|_| false),
        OsString::from("cmd.exe"),
        "and cmd.exe when even COMSPEC is missing"
    );
}

/// A shell the user chose is the one that starts, on either platform, as long as Windows can
/// find it: Git Bash exports a POSIX path the Windows loader cannot start.
#[test]
fn the_users_own_shell_wins_when_it_can_start() {
    let chosen = |key: &str| (key == "SHELL").then(|| OsString::from("/usr/bin/fish"));
    assert_eq!(
        shell(true, &chosen, &|_| true, &|_| true),
        OsString::from("/usr/bin/fish")
    );
    assert_eq!(
        shell(true, &chosen, &|_| false, &|program| program == "pwsh.exe"),
        OsString::from("pwsh.exe"),
        "a shell Windows cannot start falls through to the default"
    );
}

/// Unix keeps its own rule: `SHELL`, else `/bin/sh`, with no existence check to get in the
/// way of the shell it has always started.
#[test]
fn unix_keeps_shell_and_bin_sh() {
    let none = |_: &str| None;
    assert_eq!(
        shell(false, &none, &|_| true, &|_| true),
        OsString::from("/bin/sh")
    );
    assert_eq!(
        shell(
            false,
            &|key: &str| (key == "SHELL").then(|| OsString::from("/bin/zsh")),
            &|_| false,
            &|_| false
        ),
        OsString::from("/bin/zsh"),
        "a shell Unix cannot find is still the one it tries"
    );
}

/// The quoting family is only ever what the spawn path detects: `sh`/`bash`/`zsh` take POSIX
/// quoting and fish its own; elvish and every other shell stay unknown, so a follow-up `cd`
/// declines into them rather than mistyping.
#[test]
fn only_the_detected_shells_claim_a_quoting_family() {
    for shell in ["/bin/sh", "/usr/bin/bash", "/usr/bin/zsh"] {
        assert_eq!(
            family_of(Path::new(shell)),
            ShellFamily::Posix,
            "{shell} quotes POSIX-style"
        );
    }
    assert_eq!(
        family_of(Path::new("/usr/bin/fish")),
        ShellFamily::Fish,
        "fish quotes its own way"
    );
    for shell in ["/usr/bin/elvish", "/usr/bin/nu", "/bin/dash", "pwsh.exe"] {
        assert_eq!(
            family_of(Path::new(shell)),
            ShellFamily::Other,
            "{shell} is not guessed at"
        );
    }
}

#[test]
fn the_queue_gives_one_budget_at_a_time_and_keeps_the_rest() {
    let incoming = Incoming::new();
    assert_eq!(incoming.len(), 0);
    assert!(incoming.take(64).is_empty());
    incoming.push(b"0123456789");
    assert_eq!(incoming.len(), 10);
    assert_eq!(incoming.take(4), b"0123");
    assert_eq!(incoming.len(), 6);
    assert!(
        incoming.lag() > Duration::ZERO,
        "the rest of the chunk is still waiting"
    );
    assert_eq!(incoming.take(64), b"456789");
    assert_eq!(incoming.len(), 0);
    assert_eq!(incoming.lag(), Duration::ZERO, "nothing is waiting now");
    incoming.push(b"x");
    assert!(incoming.lag() > Duration::ZERO, "a queued byte is late");
    incoming.close();
}

/// The reader's wake pattern, against a counting stand-in for the window waker: queue the
/// bytes, then ask for a frame only when none is pending.
#[cfg(not(target_arch = "wasm32"))]
fn reader_push(
    incoming: &Incoming,
    pending: &AtomicBool,
    wakes: &std::sync::atomic::AtomicUsize,
    bytes: &[u8],
) {
    incoming.push(bytes);
    if !pending.swap(true, Ordering::AcqRel) {
        wakes.fetch_add(1, Ordering::SeqCst);
    }
}

/// A push that lands after a drain cleared `pending` at entry but before the drain's parse
/// loop empties the queue is consumed by that same drain: the parse loop's next take finds
/// nothing and breaks, the queue reads empty at the drain's end, and no frame is re-asked
/// for. The drain must still clear `pending` there, or the push's `false->true` swap stays
/// set and the next push swaps `true->true` and never wakes, stalling output until an
/// unrelated event.
///
/// The interleaving is forced, not timed: a pusher thread holds the queue lock, so the
/// drain's parse cannot take anything until it lets go, and it pushes only once the
/// drain's entry clear is visible. The push therefore always lands mid-drain, after the
/// clear and before the take that empties the queue.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pty_pending_push_during_drain_does_not_lose_next_wake() {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    use crate::engine::Engine;

    // The reader thread the spawn starts holds the original queue, flag and no-op waker.
    // Replacing all three on the engine leaves this test staging every push itself.
    let noop: Waker = Arc::new(|| {});
    let mut engine = Engine::spawn(
        &std::env::temp_dir(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        crate::theme(true),
        noop,
    )
    .expect("a shell on a pty");
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let wake: Waker = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    engine.incoming = Arc::new(Incoming::new());
    engine.pending = Arc::new(AtomicBool::new(false));
    engine.wake = wake;

    reader_push(&engine.incoming, &engine.pending, &wakes, b"first");
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        1,
        "the first push asks for a frame"
    );

    let locked = Arc::new(AtomicBool::new(false));
    let pusher = std::thread::spawn({
        let (incoming, pending, wakes, locked) = (
            Arc::clone(&engine.incoming),
            Arc::clone(&engine.pending),
            Arc::clone(&wakes),
            Arc::clone(&locked),
        );
        move || {
            let mut queue = incoming.queue.lock().expect("the queue is not poisoned");
            locked.store(true, Ordering::Release);
            // The drain's parse is blocked on this lock, so this push lands after the
            // drain's entry clear and before the take that would empty the queue.
            while pending.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            // Still holding the lock the parse loop waits on, so extend in place (push
            // would re-lock): the reader's order, bytes first, then the swap. The swap
            // stays under the lock too: dropping it first would let the drain take and
            // reach its end-of-drain clear between the extend and the swap, leaving
            // `pending` set when the push finally swaps — harmless in the engine (the
            // counted wake still asks for a frame and that frame's entry clear resets
            // it) but a coin flip for the assertions below.
            queue.extend(b"second");
            if !pending.swap(true, Ordering::AcqRel) {
                wakes.fetch_add(1, Ordering::SeqCst);
            }
            drop(queue);
        }
    });
    while !locked.load(Ordering::Acquire) {
        std::thread::yield_now();
    }

    engine.drain();
    pusher.join().expect("the pusher finishes");

    assert_eq!(
        engine.incoming.len(),
        0,
        "the drain consumed the push that landed during it"
    );
    assert!(
        !engine.pending.load(Ordering::Acquire),
        "a drain that consumed a mid-drain push leaves nothing pending"
    );
    reader_push(&engine.incoming, &engine.pending, &wakes, b"third");
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        3,
        "the next push after a consumed mid-drain push wakes again"
    );
    engine.kill();
}
