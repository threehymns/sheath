//! The kernel's contract, driven through a stand-in app enum: no window, no files.

use actions::{Action, Keybinds, Outcome, Recorder};
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Shortcut, ShortcutError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Test {
    Rename,
    Copy,
    Unbound,
}

impl Action for Test {
    const ALL: &'static [Self] = &[Test::Rename, Test::Copy, Test::Unbound];

    fn from_id(id: &str) -> Option<Test> {
        Test::ALL.iter().copied().find(|action| action.id() == id)
    }

    fn id(self) -> &'static str {
        match self {
            Test::Rename => "rename",
            Test::Copy => "copy",
            Test::Unbound => "unbound",
        }
    }

    fn label(self) -> &'static str {
        self.id()
    }

    fn default_chord(self) -> Option<&'static str> {
        match self {
            Test::Rename => Some("f2"),
            Test::Copy => Some("ctrl+c"),
            Test::Unbound => None,
        }
    }
}

fn chord(text: &str) -> Shortcut {
    text.parse().expect("the test's chord parses")
}

fn press(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

#[test]
fn every_action_round_trips_through_its_id() {
    for action in Test::ALL {
        assert_eq!(Test::from_id(action.id()), Some(*action));
    }
    assert_eq!(Test::from_id("missing"), None);
}

#[test]
fn defaults_are_bound_and_an_unbound_action_has_no_chord() {
    let binds = Keybinds::<Test>::defaults();
    assert_eq!(binds.chord(Test::Rename), Some(&chord("f2")));
    assert_eq!(binds.chord(Test::Copy), Some(&chord("ctrl+c")));
    assert_eq!(binds.chord(Test::Unbound), None);
    assert!(!binds.is_custom(Test::Rename));
}

#[test]
fn a_chord_taken_by_another_action_is_a_conflict() {
    let mut binds = Keybinds::<Test>::defaults();
    assert!(
        matches!(
            binds.set(Test::Rename, Some(&chord("ctrl+c"))),
            Err(ShortcutError::Conflict)
        ),
        "Copy already holds Ctrl+C"
    );
    assert!(binds.set(Test::Rename, Some(&chord("ctrl+r"))).is_ok());
    assert!(binds.is_custom(Test::Rename));
}

#[test]
fn reset_restores_the_default_and_clearing_unbinds() {
    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(Test::Copy, None)
        .expect("clearing always succeeds");
    assert_eq!(binds.chord(Test::Copy), None);
    binds.reset(Test::Copy);
    assert_eq!(binds.chord(Test::Copy), Some(&chord("ctrl+c")));

    binds
        .set(Test::Rename, Some(&chord("ctrl+r")))
        .expect("Ctrl+R is free");
    assert!(binds.is_custom(Test::Rename));
    binds.reset(Test::Rename);
    assert!(!binds.is_custom(Test::Rename));
}

#[test]
fn entries_cannot_load_a_conflict_the_first_claimant_keeps_the_chord() {
    // Rename is declared before Copy, so it keeps Ctrl+C and Copy is dropped unbound, even
    // though Ctrl+C is Copy's default and the entry never named Copy.
    let binds = Keybinds::<Test>::from_entries([(Test::Rename, Some(chord("ctrl+c")))]);
    assert_eq!(binds.chord(Test::Rename), Some(&chord("ctrl+c")));
    assert_eq!(binds.chord(Test::Copy), None);

    // Declaration order, not entry order: Rename wins F3 although Copy's entry came first.
    let binds = Keybinds::<Test>::from_entries([
        (Test::Copy, Some(chord("f3"))),
        (Test::Rename, Some(chord("f3"))),
    ]);
    assert_eq!(binds.chord(Test::Rename), Some(&chord("f3")));
    assert_eq!(binds.chord(Test::Copy), None);
}

#[test]
fn reset_does_not_steal_a_chord_another_action_now_holds() {
    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(Test::Copy, None)
        .expect("clearing always succeeds");
    binds
        .set(Test::Rename, Some(&chord("ctrl+c")))
        .expect("Ctrl+C is free once Copy lets go");
    binds.reset(Test::Copy);
    assert_eq!(
        binds.chord(Test::Copy),
        None,
        "Copy's default belongs to Rename now, so resetting Copy keeps its binding"
    );
    assert_eq!(binds.chord(Test::Rename), Some(&chord("ctrl+c")));
}

#[test]
fn entries_apply_over_the_defaults() {
    let binds =
        Keybinds::<Test>::from_entries([(Test::Rename, Some(chord("f3"))), (Test::Copy, None)]);
    assert_eq!(binds.chord(Test::Rename), Some(&chord("f3")));
    assert_eq!(binds.chord(Test::Copy), None);
    assert_eq!(binds.chord(Test::Unbound), None);
}

#[test]
fn matches_reads_the_physical_key() {
    let binds = Keybinds::<Test>::defaults();
    assert!(binds.matches(Test::Rename, &press(Key::Function(2))));
    assert!(!binds.matches(Test::Rename, &press(Key::Function(3))));
    assert!(!binds.matches(Test::Copy, &press(Key::Function(2))));
}

fn press_with(key: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key, mods }
}

#[test]
fn a_shifted_glyph_matches_the_key_it_is_shifted_from() {
    let shift_ctrl = Mods {
        shift: true,
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let mut binds = Keybinds::<Test>::defaults();
    // The shipped Linux form of ToggleHidden is Shift+Ctrl+Period: its event carries `>`.
    binds
        .set(Test::Rename, Some(&chord("shift+ctrl+period")))
        .expect("Shift+Ctrl+Period is free");
    assert!(binds.matches(Test::Rename, &press_with(Key::Command('>'), shift_ctrl)));
    assert!(binds.matches(
        Test::Rename,
        &press_with(Key::Text(">".to_owned()), shift_ctrl)
    ));
    assert!(
        !binds.matches(
            Test::Rename,
            &press_with(
                Key::Command('>'),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                }
            )
        ),
        "without Shift the chord does not match, modifiers apart"
    );

    binds
        .set(Test::Rename, Some(&chord("shift+ctrl+1")))
        .expect("Shift+Ctrl+1 is free");
    assert!(binds.matches(Test::Rename, &press_with(Key::Command('!'), shift_ctrl)));
    binds
        .set(Test::Rename, Some(&chord("ctrl+1")))
        .expect("Ctrl+1 is free once Shift+Ctrl+1 let go");
    assert!(
        !binds.matches(
            Test::Rename,
            &press_with(
                Key::Command('!'),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                }
            )
        ),
        "a shifted glyph without Shift held is not the unshifted key"
    );
    assert!(binds.matches(
        Test::Rename,
        &press_with(
            Key::Command('1'),
            Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            }
        )
    ));
}

#[test]
fn insert_and_printscreen_match_their_chords() {
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(Test::Rename, Some(&chord("ctrl+insert")))
        .expect("Ctrl+Insert is free");
    assert!(binds.matches(Test::Rename, &press_with(Key::Insert, ctrl)));
    binds
        .set(Test::Rename, Some(&chord("ctrl+printscreen")))
        .expect("Ctrl+PrintScreen is free");
    assert!(binds.matches(Test::Rename, &press_with(Key::PrintScreen, ctrl)));
}

#[test]
fn an_altgr_glyph_matches_the_key_its_layout_puts_it_on() {
    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(Test::Rename, Some(&chord("ctrl+alt+e")))
        .expect("Ctrl+Alt+E is free");
    assert!(binds.matches(
        Test::Rename,
        &press_with(
            Key::Command('€'),
            Mods {
                ctrl: true,
                cmd: true,
                alt: true,
                ..Mods::default()
            }
        )
    ));
}

#[test]
fn a_recorded_shift_digit_matches_the_shifted_glyph_event() {
    // The recorder binds the physical key and the held modifiers, so recording
    // Shift+Ctrl+Digit1 must be the chord the `!` event carries.
    let mut recorder = Recorder::default();
    recorder.begin();
    let outcome = recorder.input(&PhysicalInput::Key {
        key: PhysicalKeyCode::Digit1,
        mods: Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: Mods::default(),
    });
    let Outcome::Change(Some(recorded)) = outcome else {
        panic!("Shift+Ctrl+Digit1 records a chord");
    };
    assert_eq!(recorded, chord("shift+ctrl+1"));

    let mut binds = Keybinds::<Test>::defaults();
    binds
        .set(Test::Rename, Some(&recorded))
        .expect("the recorded chord is free");
    assert!(binds.matches(
        Test::Rename,
        &press_with(
            Key::Command('!'),
            Mods {
                shift: true,
                ctrl: true,
                cmd: true,
                ..Mods::default()
            }
        )
    ));
}

#[test]
fn keycaps_and_menu_labels_come_from_the_chord() {
    let binds = Keybinds::<Test>::defaults();
    assert!(!binds.keycaps(Test::Rename).is_empty());
    assert!(binds.keycaps(Test::Unbound).is_empty());
    assert_eq!(binds.menu_label(Test::Unbound), "");
}

#[test]
fn cached_labels_track_set_clear_and_reset() {
    fn expected(text: &str) -> (Vec<String>, String, String) {
        let chord = chord(text);
        let caps = chord.menu_keycaps();
        let separator = if cfg!(target_os = "macos") { "" } else { "+" };
        (caps.clone(), chord.to_string(), caps.join(separator))
    }

    let mut binds = Keybinds::<Test>::defaults();
    let (caps, accelerator, menu_label) = expected("f2");
    assert_eq!(binds.keycaps_slice(Test::Rename), caps.as_slice());
    assert_eq!(binds.accelerator(Test::Rename), accelerator);
    assert_eq!(binds.menu_label(Test::Rename), menu_label);

    binds
        .set(Test::Rename, Some(&chord("ctrl+r")))
        .expect("Ctrl+R is free");
    let (caps, accelerator, menu_label) = expected("ctrl+r");
    assert_eq!(binds.keycaps_slice(Test::Rename), caps.as_slice());
    assert_eq!(binds.keycaps(Test::Rename), caps);
    assert_eq!(binds.accelerator(Test::Rename), accelerator);
    assert_eq!(binds.menu_label(Test::Rename), menu_label);

    binds
        .set(Test::Rename, None)
        .expect("clearing always succeeds");
    assert!(binds.keycaps_slice(Test::Rename).is_empty());
    assert!(binds.keycaps(Test::Rename).is_empty());
    assert_eq!(binds.accelerator(Test::Rename), "");
    assert_eq!(binds.menu_label(Test::Rename), "");

    binds.reset(Test::Rename);
    let (caps, accelerator, menu_label) = expected("f2");
    assert_eq!(binds.keycaps_slice(Test::Rename), caps.as_slice());
    assert_eq!(binds.accelerator(Test::Rename), accelerator);
    assert_eq!(binds.menu_label(Test::Rename), menu_label);
    assert!(!binds.is_custom(Test::Rename));
}

#[test]
#[ignore = "perf bench: run with --release --ignored --nocapture"]
fn perf_keybinds_render() {
    let binds = Keybinds::<Test>::defaults();
    let work = |binds: &Keybinds<Test>| -> usize {
        let mut total = 0usize;
        for action in Test::ALL {
            total += usize::from(std::hint::black_box(binds.is_custom(*action)));
            total += binds
                .keycaps(*action)
                .iter()
                .map(std::hint::black_box)
                .map(String::len)
                .sum::<usize>();
            total += std::hint::black_box(binds.menu_label(*action)).len();
            total += std::hint::black_box(binds.accelerator(*action)).len();
        }
        total
    };
    let work_slice = |binds: &Keybinds<Test>| -> usize {
        let mut total = 0usize;
        for action in Test::ALL {
            total += usize::from(std::hint::black_box(binds.is_custom(*action)));
            total += binds
                .keycaps_slice(*action)
                .iter()
                .map(std::hint::black_box)
                .map(String::len)
                .sum::<usize>();
            total += std::hint::black_box(binds.menu_label(*action)).len();
            total += std::hint::black_box(binds.accelerator(*action)).len();
        }
        total
    };
    let median_ms = |work: &dyn Fn(&Keybinds<Test>) -> usize| -> f64 {
        std::hint::black_box(work(&binds));
        let mut samples = Vec::with_capacity(21);
        for _ in 0..21 {
            let at = std::time::Instant::now();
            for _ in 0..10_000 {
                std::hint::black_box(work(&binds));
            }
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    println!(
        "perf_keybinds_render median_ms_per_10k={:.3} samples=21",
        median_ms(&work)
    );
    println!(
        "perf_keybinds_render_slice median_ms_per_10k={:.3} samples=21",
        median_ms(&work_slice)
    );
    // The keybind editor's per-row labels as `recorder_field` used to draw them: a
    // non-recording `Recorder::keycaps` re-renders the chord on every rebuild, while the
    // slice arm borrows the cached menu keycaps and only joins the displayed row.
    let recorder = Recorder::default();
    let work_recorder = |binds: &Keybinds<Test>| -> usize {
        let mut total = 0usize;
        for action in Test::ALL {
            let labels = recorder.keycaps(binds.chord(*action));
            total += std::hint::black_box(labels.join(" ")).len();
            total += labels
                .iter()
                .map(std::hint::black_box)
                .map(String::len)
                .sum::<usize>();
        }
        total
    };
    let work_slice_join = |binds: &Keybinds<Test>| -> usize {
        let mut total = 0usize;
        for action in Test::ALL {
            let labels = binds.keycaps_slice(*action);
            total += std::hint::black_box(labels.join(" ")).len();
            total += labels
                .iter()
                .map(std::hint::black_box)
                .map(String::len)
                .sum::<usize>();
        }
        total
    };
    println!(
        "perf_keybinds_render_recorder median_ms_per_10k_all_actions={:.3} samples=21",
        median_ms(&work_recorder)
    );
    println!(
        "perf_keybinds_render_slice_join median_ms_per_10k_all_actions={:.3} samples=21",
        median_ms(&work_slice_join)
    );
}
