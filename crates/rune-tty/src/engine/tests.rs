use super::*;
use rune::{Key, KeyEvent, Mods};

fn spawned(dir: &Path) -> Engine {
    let wake: Waker = Arc::new(|| {});
    Engine::spawn(dir, 40, 10, (8.0, 16.0), 2.0, crate::theme(true), wake)
        .expect("a shell on a pty")
}

fn key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

#[test]
fn the_seeded_pwd_is_unreported_until_osc7_says_so() {
    let dir = std::env::temp_dir();
    let mut engine = spawned(&dir);
    assert_eq!(engine.pwd(), Some(dir.as_path()), "seeded at spawn");
    assert!(!engine.pwd_reported(), "a seed is not a report");

    let other = dir.join("elsewhere");
    engine.feed(format!("\x1b]7;file://{}\x07", other.display()).as_bytes());
    assert_eq!(engine.pwd(), Some(other.as_path()));
    assert!(engine.pwd_reported(), "OSC 7 replaced the seed");
    engine.kill();
}

#[test]
fn send_key_marks_input_since_the_prompt() {
    let dir = std::env::temp_dir();
    let mut engine = spawned(&dir);
    engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert!(engine.at_prompt(), "an empty marked prompt is followable");

    assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
    assert!(
        !engine.at_prompt(),
        "a typed letter closes the gate at once, echo or no echo"
    );

    engine.feed(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
    engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert!(engine.at_prompt(), "the next empty prompt reopens it");
    assert!(engine.send_key(&key(Key::Enter)));
    assert!(!engine.at_prompt(), "Enter counts as input too");
    engine.kill();
}

#[test]
fn read_edge_selects_first_and_last_viewport_rows() {
    let dir = std::env::temp_dir();
    let mut engine = spawned(&dir);
    let mut screen = String::from("\x1b[2J\x1b[H");
    for row in 0..25 {
        if row > 0 {
            screen.push_str("\r\n");
        }
        screen.push_str(&format!("line-{row:02}"));
    }
    engine.feed(screen.as_bytes());
    assert!(
        engine.scrollback() >= 2,
        "25 lines at 10 rows leave scrollback to scroll into"
    );
    assert!(
        engine.set_scroll(2),
        "scrolling back two rows moves the viewport"
    );

    let first = engine
        .read_edge(false)
        .expect("the first viewport row reads back");
    assert_eq!(first.text.trim_end(), "line-13", "first row two back");
    let last = engine
        .read_edge(true)
        .expect("the last viewport row reads back");
    assert_eq!(last.text.trim_end(), "line-22", "last row two back");

    engine.fetch_edges();
    let lead = engine.lead.as_ref().expect("fetch_edges reads a lead row");
    assert_eq!(lead.text.trim_end(), "line-12", "row above the viewport");
    let trail = engine
        .trail
        .as_ref()
        .expect("fetch_edges reads a trail row");
    assert_eq!(trail.text.trim_end(), "line-23", "row below the viewport");
    engine.kill();
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_terminal_read_edge() {
    use std::hint::black_box;
    use std::time::Instant;

    let dir = std::env::temp_dir();
    let wake: Waker = Arc::new(|| {});
    let (cols, rows) = (200u16, 35u16);
    let mut engine = Engine::spawn(&dir, cols, rows, (8.0, 16.0), 2.0, crate::theme(true), wake)
        .expect("a shell on a pty");
    let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
    let mut screen = String::new();
    for row in 0..60 {
        let text: String = format!("{row:>4} {}", body.repeat(4))
            .chars()
            .take(cols as usize)
            .collect();
        screen.push_str(&text);
        screen.push_str("\r\n");
    }
    engine.feed(screen.as_bytes());
    engine.set_scroll(20);
    assert!(
        engine.scrollback() >= 20,
        "60 lines at {rows} rows leave scrollback to scroll into"
    );
    for _ in 0..5 {
        let warm = engine
            .read_edge(true)
            .expect("read_edge(true) reads a row back");
        assert!(!warm.text.is_empty(), "the last viewport row is not blank");
        black_box(warm);
        engine.fetch_edges();
    }
    let lead = engine.lead.as_ref().expect("fetch_edges reads a lead row");
    assert!(!lead.text.is_empty(), "the lead row is not blank");
    let trail = engine
        .trail
        .as_ref()
        .expect("fetch_edges reads a trail row");
    assert!(!trail.text.is_empty(), "the trail row is not blank");
    let mut edge = Vec::with_capacity(200);
    for _ in 0..200 {
        let at = Instant::now();
        let result = engine.read_edge(true);
        let elapsed = at.elapsed().as_secs_f64() * 1e3;
        black_box(result);
        edge.push(elapsed);
    }
    edge.sort_by(f64::total_cmp);
    println!(
        "read_edge(true) {cols}x{rows} scrolled 20: median {:.3} ms, p95 {:.3} ms",
        edge[edge.len() / 2],
        edge[(edge.len() as f64 * 0.95) as usize]
    );
    let mut edges = Vec::with_capacity(200);
    for _ in 0..200 {
        let at = Instant::now();
        engine.fetch_edges();
        edges.push(at.elapsed().as_secs_f64() * 1e3);
    }
    edges.sort_by(f64::total_cmp);
    println!(
        "fetch_edges {cols}x{rows} scrolled 20: median {:.3} ms, p95 {:.3} ms",
        edges[edges.len() / 2],
        edges[(edges.len() as f64 * 0.95) as usize]
    );
    engine.kill();
}
