//! The whole native path: a shell on a PTY, libghostty parsing what it writes, and a frame the
//! pane can draw. It is the one test that proves the pieces are wired together.

/// Whether the user's shell is one the pane can integrate, which is what sets the prompt marks
/// (OSC 133) and directory reports (OSC 7) these tests wait for. The environment is only read:
/// tests run in parallel, so no env is set.
#[cfg(not(target_arch = "wasm32"))]
fn shell_has_prompt_integration() -> bool {
    if matches!(
        std::env::var("SHEATH_SHELL_INTEGRATION").as_deref(),
        Ok("none" | "0" | "false")
    ) {
        return false;
    }
    let shell = std::env::var("SHELL").unwrap_or_default();
    let name = std::path::Path::new(&shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    matches!(name, "bash" | "zsh" | "fish" | "elvish")
}

/// A program that captured the mouse gets the wheel as buttons 4 and 5, and the release of the
/// button it was pressing, in the SGR encoding it asked for: the path `less`, `vim` and `htop`
/// read. Nothing is reported before it asks.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_mouse_capturing_program_gets_the_wheel_and_the_button_that_ended() {
    use ghostty_vt::mouse::{Action, Button};
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    assert!(
        engine
            .encode_mouse(Action::Press, Some(Button::Four), (3, 2), false)
            .is_empty(),
        "a program that did not ask for the mouse hears nothing"
    );
    engine.feed(b"\x1b[?1000h\x1b[?1006h");
    assert_eq!(
        engine.encode_mouse(Action::Press, Some(Button::Four), (3, 2), false),
        b"\x1b[<64;4;3M",
        "a notch up is button 4, at the pointer's own cell"
    );
    assert_eq!(
        engine.encode_mouse(Action::Press, Some(Button::Five), (3, 2), false),
        b"\x1b[<65;4;3M",
        "and a notch down is button 5"
    );
    assert_eq!(
        engine.encode_mouse(Action::Release, Some(Button::Left), (3, 2), false),
        b"\x1b[<0;4;3m",
        "the release names the button that ended, not a motion with none"
    );

    // A move with no button held is how a program hears a hover: any-event tracking (1003)
    // carries it as button 35, and the modes that only report motion while a button is down
    // do not ask for it at all.
    assert!(
        engine
            .encode_mouse(Action::Motion, None, (5, 1), false)
            .is_empty(),
        "press/release tracking (1000) has no motion to report"
    );
    engine.feed(b"\x1b[?1003h");
    assert_eq!(
        engine.encode_mouse(Action::Motion, None, (5, 1), false),
        b"\x1b[<35;6;2M",
        "a bare move names no button"
    );
}

/// A shell that exits is reported, which is what closes the pane, and the standalone terminal
/// window with it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_shell_that_exits_is_reported() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    assert!(
        !engine.shell_exited(),
        "a shell that just started is running"
    );
    engine.write(b"exit\r");
    let mut seen = false;
    for _ in 0..240 {
        engine.drain();
        if engine.shell_exited() {
            seen = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(seen, "the shell's exit reached the pane");
}

/// The shell is started with the terminal Ghostty's core actually is, not the plain xterm the
/// pane used to claim: programs read `TERM` and `TERM_PROGRAM` to decide which of its features
/// they may use.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn the_shell_is_told_it_is_on_ghostty_s_terminfo() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    engine.write(b"printf '%s %s\\n' \"$TERM\" \"$TERM_PROGRAM\"\r");
    let mut seen = false;
    for _ in 0..240 {
        engine.drain();
        if engine
            .frame()
            .lines
            .iter()
            .any(|line| line.text.contains("xterm-ghostty ghostty"))
        {
            seen = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(seen, "the shell sees the terminal the core emulates");
}

/// Opening the pane again for another folder takes the running shell there: a `cd` is typed
/// for it, the way a paste would be, and the shell's own report answers from the new folder.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn opening_the_pane_for_another_folder_takes_the_shell_there() {
    use crate::tests::helpers::*;
    // The follow only happens at a marked prompt, so this needs a shell the pane can
    // integrate (which sets the prompt marks); without one there is nothing to check.
    if !shell_has_prompt_integration() {
        eprintln!("skipping: SHELL has no prompt integration");
        return;
    }
    let dir = fixture();
    let here = dir.path().join("alpha");
    let mut app = app(&dir);
    // The window's own setup arms the waker a spawn needs; a bare runtime has none.
    crate::app::setup(&mut app, std::sync::Arc::new(|| {}) as rune::Waker);
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(1.0 / 60.0);
    // Past the seeded directory: the follow into `here` is only typed once the shell has
    // marked its first prompt, so wait until that prompt is drawn, not just spawned.
    let mut spawned = false;
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        if rt.state.term.pwd() == Some(dir.path().to_path_buf()) && rt.state.term.at_prompt() {
            spawned = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        spawned,
        "the shell started in the folder it was opened in: pwd={:?} error={:?} open={}",
        rt.state.term.pwd(),
        rt.state.term.error,
        rt.state.term.is_open()
    );
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    // The follow types only at an empty prompt, so wait until the shell shows one.
    let mut ready = false;
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        if rt.state.term.shell_input_ready() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ready, "the shell reached an empty prompt");

    rt.state.term.open(here.clone());
    // Bracketed paste (fish asks for it) inserts a trailing newline literally instead of
    // submitting the line, so the command is pasted whole and Return is sent as a key.
    rt.state.term.paste("echo WHERE:$PWD");
    rt.state.term.key(&rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods::default(),
    });
    // The shell reports the folder the `cd` took it to (OSC 7), as it reported the folder
    // it started in above.
    let mut there = false;
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        if rt.state.term.pwd().as_deref() == Some(here.as_path()) {
            there = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        there,
        "the shell followed the pane to the folder it was opened in"
    );
    rt.state.term.close();
}

/// The prompt gate a follow-up `cd` is typed through: no OSC 133 mark, no follow; a mark
/// with an empty line, follow; a typed character — echoed into the line or written straight
/// to the PTY — or a running command, no follow until the next empty prompt.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_prompt_gate_opens_on_a_mark_and_closes_on_typed_input() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    assert!(
        !engine.at_prompt(),
        "a shell that has marked no prompt is never followed into"
    );

    engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert!(
        engine.at_prompt(),
        "the prompt mark with an empty line is followable"
    );

    engine.feed(b"x");
    assert!(
        !engine.at_prompt(),
        "a character echoed at the prompt closes the gate"
    );

    engine.feed(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
    assert!(
        !engine.at_prompt(),
        "a running (here, just-finished) command is not a prompt"
    );

    engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert!(
        engine.at_prompt(),
        "the next empty prompt opens the gate again"
    );

    engine.write(b"y");
    assert!(
        !engine.at_prompt(),
        "input written to the PTY closes the gate before its echo arrives"
    );
}

/// Navigating the window to a folder takes a shell at its empty prompt there with it: the
/// shell's own directory report answers from the new folder, with no explicit open.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn navigating_to_a_folder_takes_an_idle_shell_there() {
    use crate::tests::helpers::*;
    // The follow only happens at a marked prompt, so this needs a shell the pane can
    // integrate (which sets the prompt marks); without one there is nothing to check.
    if !shell_has_prompt_integration() {
        eprintln!("skipping: SHELL has no prompt integration");
        return;
    }
    let dir = fixture();
    let here = dir.path().join("alpha");
    let mut app = app(&dir);
    crate::app::setup(&mut app, std::sync::Arc::new(|| {}) as rune::Waker);
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(1.0 / 60.0);
    // The seeded directory reads right at spawn, before the first prompt: wait until the
    // prompt itself has been drawn (and with it, parsed and synced), or the navigation's
    // follow would decline into a shell that has marked nothing yet.
    let mut spawned = false;
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        if rt.state.term.pwd() == Some(dir.path().to_path_buf()) && rt.state.term.at_prompt() {
            spawned = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(spawned, "the shell started in the folder it was opened in");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    rt.state.navigate(here.clone());
    let mut there = false;
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        if rt.state.term.pwd() == Some(here.clone()) {
            there = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        there,
        "navigating took the idle shell to the folder: pwd={:?} cwd={:?}",
        rt.state.term.pwd(),
        rt.state.cwd
    );
    rt.state.term.close();
}

/// Search walks Ghostty's matcher over the screen and its history, marks every match it found
/// on the rows the pane draws, and moves to the newest one first.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_search_marks_the_matches_it_finds_and_walks_them() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    engine.feed(b"\x1b[2J\x1b[Hone two\r\nthree two");

    assert!(engine.search("two"));
    assert_eq!(
        engine.search_count(),
        Some((2, Some(0))),
        "both matches are found, and the newest is selected"
    );
    let frame = engine.frame();
    assert_eq!(
        frame.lines[0].matches.first().map(|mark| mark.cols),
        Some((4, 6)),
        "the match on the first row covers the word"
    );
    assert_eq!(
        frame.lines[1].matches.first().map(|mark| mark.cols),
        Some((6, 8))
    );
    assert!(
        frame
            .lines
            .iter()
            .flat_map(|line| &line.matches)
            .any(|mark| mark.current),
        "the selected match draws stronger"
    );

    assert!(engine.search_next());
    assert_eq!(
        engine.search_count().map(|(_, selected)| selected),
        Some(Some(1)),
        "next walks to the older match"
    );

    engine.end_search();
    assert!(!engine.searching());
    assert!(
        engine
            .frame()
            .lines
            .iter()
            .all(|line| line.matches.is_empty()),
        "closing the search leaves no marks behind"
    );
}

/// Double, triple and select-all read the grid through Ghostty's own selection rules, so the
/// words and lines they take are the ones a terminal selects.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_double_click_takes_a_word_and_a_triple_click_its_line() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    engine.feed(b"\x1b[2J\x1b[Hfoo bar baz");

    assert!(engine.begin_selection((5, 0), 2, false));
    assert_eq!(engine.selected().as_deref(), Some("bar"));

    assert!(engine.begin_selection((5, 0), 3, false));
    assert_eq!(engine.selected().as_deref(), Some("foo bar baz"));

    // A drag after a double click keeps the word it started on and the one under the pointer.
    assert!(engine.begin_selection((0, 0), 2, false));
    assert!(engine.select_to((10, 0)));
    assert_eq!(engine.selected().as_deref(), Some("foo bar baz"));

    // Alt+drag is a block: the columns between the ends, on every row between them.
    engine.feed(b"\x1b[2J\x1b[Habcdef\r\nghijkl\r\nmnopqr");
    engine.clear_selection();
    assert!(
        !engine.begin_selection((1, 0), 1, true),
        "the press alone selects nothing"
    );
    assert!(engine.select_to((3, 2)));
    assert_eq!(
        engine.selected().as_deref(),
        Some("bcd\nhij\nnop"),
        "a block takes the same columns from each row"
    );

    // Select-all covers the screen and the empty rows below it, trimmed on the way out.
    engine.feed(b"\x1b[2J\x1b[Hfoo bar baz");
    assert!(engine.select_all());
    let all = engine.selected().expect("everything is selected");
    assert_eq!(all.trim_end(), "foo bar baz");

    engine.clear_selection();
    assert_eq!(engine.selected(), None);
}
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn a_shell_starts_on_a_pty_and_its_output_reaches_the_grid() {
    use rune_tty::engine::Engine;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = Engine::spawn(
        dir.path(),
        40,
        10,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .expect("a shell on a pty");
    engine.write(b"printf 'sheath-ok\\n'\r");
    let mut seen = false;
    for _ in 0..240 {
        engine.drain();
        if engine
            .frame()
            .lines
            .iter()
            .any(|line| line.text.contains("sheath-ok"))
        {
            seen = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(seen, "the shell's output reached the grid");

    // A resize reflows the terminal, and the next frame is the new size.
    assert!(engine.resize(60, 12, (8.0, 16.0), 2.0));
    engine.drain();
    let frame = engine.frame();
    assert_eq!((frame.cols, frame.rows), (60, 12));

    // More lines than the viewport leaves history to scroll through, and scrolling back shows
    // different rows than the live tail does.
    // Enough short lines to push rows out of a 12-row viewport into history.
    engine.write(b"yes history-line | head -40\r");
    let mut kept = false;
    let mut most = 0;
    for _ in 0..240 {
        engine.drain();
        most = most.max(engine.scrollback());
        if most >= 20 {
            kept = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        kept,
        "the rows that left the viewport are kept as history: {most}"
    );
    let live: Vec<String> = engine
        .frame()
        .lines
        .iter()
        .map(|l| l.text.clone())
        .collect();
    assert!(engine.set_scroll(8));
    let back: Vec<String> = engine
        .frame()
        .lines
        .iter()
        .map(|l| l.text.clone())
        .collect();
    assert_ne!(live, back, "scrolling back shows other rows");

    // A fractional scroll draws the rows above and below the viewport into the strips at the
    // edges: they are the rows the viewport steps to, so nothing fills in abruptly.
    let above = {
        assert!(engine.set_scroll(9));
        engine.frame().lines[0].text.clone()
    };
    let below = {
        assert!(engine.set_scroll(7));
        engine.frame().lines[0].text.clone()
    };
    assert!(engine.set_scroll(8));
    engine.ensure_edges(true);
    let edges = engine.frame();
    assert_eq!(
        edges.lead.expect("the row above the viewport").text,
        above,
        "the overscan row at the top is the one about to scroll in"
    );
    assert_eq!(
        edges.trail.expect("the row below the viewport").text,
        below,
        "the overscan row at the bottom is the one the viewport steps out to"
    );
    assert!(engine.set_scroll(0), "and the bottom pins again");
    engine.ensure_edges(true);
    assert!(
        engine.frame().trail.is_none(),
        "the live tail has no row below it"
    );
    engine.ensure_edges(false);
    assert!(
        engine.frame().lead.is_none(),
        "and both are dropped at a whole-row offset"
    );
}
