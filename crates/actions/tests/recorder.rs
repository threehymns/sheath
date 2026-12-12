//! The recorder's contract: a plain Escape cancels and a plain Backspace clears, while either
//! key with modifiers held names a chord like any other.

use actions::{Outcome, Recorder};
use rune::{Mods, PhysicalInput, PhysicalKeyCode, Shortcut};

fn key(key: PhysicalKeyCode, mods: Mods) -> PhysicalInput {
    PhysicalInput::Key {
        key,
        mods,
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

#[test]
fn plain_backspace_clears_and_plain_escape_cancels() {
    let mut recorder = Recorder::default();
    recorder.begin();
    assert!(matches!(
        recorder.input(&key(PhysicalKeyCode::Backspace, Mods::default())),
        Outcome::Change(None)
    ));

    recorder.begin();
    assert!(matches!(
        recorder.input(&key(PhysicalKeyCode::Escape, Mods::default())),
        Outcome::Consumed
    ));
    assert!(
        !recorder.is_recording(),
        "plain Escape cancels the recording"
    );
}

#[test]
fn ctrl_backspace_records_instead_of_clearing() {
    let mut recorder = Recorder::default();
    recorder.begin();
    match recorder.input(&key(PhysicalKeyCode::Backspace, ctrl())) {
        Outcome::Change(Some(shortcut)) => {
            let expected: Shortcut = "ctrl+backspace".parse().expect("the chord parses");
            assert_eq!(shortcut, expected);
        }
        _ => panic!("Ctrl+Backspace should be recorded as a chord, not a command"),
    }
}

#[test]
fn a_modified_escape_is_a_chord_not_a_cancel() {
    let mut recorder = Recorder::default();
    recorder.begin();
    let _ = recorder.input(&key(PhysicalKeyCode::Escape, ctrl()));
    assert!(
        recorder.is_recording(),
        "Ctrl+Escape falls through to chord recording instead of cancelling"
    );
}
