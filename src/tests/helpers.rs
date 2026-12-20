//! Shared fixtures and drivers: the folders the tests open, and the runtime helpers that
//! click, key and drag in them.

use std::fs;

use rune::text::TextSystem;
use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime, WheelEvent};
use tempfile::TempDir;

use crate::app::App;
use crate::keybinds::{Action, Keybinds};
use crate::settings::Settings;
use crate::ui;

pub(super) fn fixture() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    populate(&dir);
    dir
}

pub(super) fn long_folder(count: usize) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..count {
        fs::write(dir.path().join(format!("file{i:02}.txt")), "x").unwrap();
    }
    dir
}

pub(super) fn populate(dir: &TempDir) {
    fs::create_dir(dir.path().join("alpha")).unwrap();
    fs::create_dir(dir.path().join(".secret")).unwrap();
    fs::write(dir.path().join("file2.txt"), "two").unwrap();
    fs::write(dir.path().join("file10.txt"), "ten!").unwrap();
    fs::write(dir.path().join("notes.md"), "# Notes\n\nHello preview.\n").unwrap();
}

pub(super) fn app(dir: &TempDir) -> App {
    let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
    app.store = crate::config::Store::none();
    app.keybinds = Keybinds::defaults();
    app.recorders = Keybinds::recorders();
    app.inspector.set_open(app.config.inspector);
    app.views = crate::views::Views::default();
    app.rules = crate::rules::Rules::default();
    app.rule_error = None;
    app.reload();
    app.settle_scan();
    app
}

pub(super) fn app_in_config_dir(dir: &TempDir) -> (App, std::path::PathBuf) {
    let path = dir.path().join("keybinds.kdl");
    let mut app = app(dir);
    app.store = crate::config::Store::at(dir.path().to_path_buf());
    app.keybinds = actions_kdl::keybinds::read(app.store.doc(crate::config::KEYBINDS));
    app.recorders = Keybinds::recorders();
    app.config = Settings::from_doc(app.store.doc(crate::config::CONFIG));
    app.inspector.set_open(app.config.inspector);
    app.views = crate::views::Views::at(dir.path().join("views.kdl"));
    app.reload_rules();
    app.reload();
    app.settle_scan();
    (app, path)
}

pub(super) fn saved_settings(dir: &TempDir) -> Settings {
    let store = crate::config::Store::at(dir.path().to_path_buf());
    Settings::from_doc(store.doc(crate::config::CONFIG))
}

pub(super) fn saved_keybinds(dir: &TempDir) -> Keybinds {
    let store = crate::config::Store::at(dir.path().to_path_buf());
    actions_kdl::keybinds::read(store.doc(crate::config::KEYBINDS))
}

pub(super) fn names(app: &App) -> Vec<&str> {
    (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.name.as_str())
        .collect()
}

pub(super) fn runtime(app: App) -> Runtime<App> {
    let text = TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let mut rt = Runtime::with_text(app, ui::view, (1180.0, 760.0), Env::new(true, 2.0), text);
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);
    // An in-memory clipboard: a headless test has no OS session to read, and copy/paste
    // round-trips through it exactly as through the desktop's.
    let memory = rune::clipboard::memory();
    rt.use_clipboard(&memory);
    rt
}

pub(super) fn open_settings(rt: &mut Runtime<App>) {
    rt.frame(0.0);
    click(rt, "open-settings");
}

pub(super) fn key(rt: &mut Runtime<App>, event: KeyEvent) {
    rt.key(event);
    rt.frame(0.1);
}

pub(super) fn plain(event: Key) -> KeyEvent {
    KeyEvent {
        key: event,
        mods: Mods::default(),
    }
}

pub(super) fn type_text(rt: &mut Runtime<App>, text: &str) {
    key(
        rt,
        KeyEvent {
            key: Key::Text(text.into()),
            mods: Mods::default(),
        },
    );
}

pub(super) fn find_shortcut(rt: &mut Runtime<App>) {
    key(
        rt,
        KeyEvent {
            key: Key::Command('f'),
            mods: command(),
        },
    );
}

pub(super) fn settle(rt: &mut Runtime<App>, frames: usize) {
    for _ in 0..frames {
        rt.frame(0.04);
    }
}

pub(super) fn selected_search_index(rt: &Runtime<App>) -> Option<usize> {
    let hits = rt.state.settings_search_hits();
    rt.state.settings_search_selected(&hits)
}

pub(super) fn focused_key(rt: &Runtime<App>) -> Option<String> {
    let tree = rt.accessibility_tree();
    tree.nodes.iter().find_map(|(id, node)| {
        (*id == tree.focus)
            .then(|| node.author_id().map(str::to_owned))
            .flatten()
    })
}

pub(super) fn focused_label(rt: &Runtime<App>) -> Option<String> {
    let tree = rt.accessibility_tree();
    tree.nodes.iter().find_map(|(id, node)| {
        (*id == tree.focus)
            .then(|| node.label().map(str::to_owned))
            .flatten()
    })
}

pub(super) fn inside(rt: &Runtime<App>, key: &str, scope: &str) -> bool {
    let Some((rect, _)) = rt.presented(key) else {
        return false;
    };
    let Some((panel, _)) = rt.presented(scope) else {
        return false;
    };
    rect[1] + 0.5 >= panel[1] && rect[1] + rect[3] <= panel[1] + panel[3] + 0.5
}

pub(super) fn open_rule_editor(rt: &mut Runtime<App>) {
    rt.frame(0.0);
    click(rt, "open-settings");
    click(rt, "settings-tab-rules");
    click(rt, "rule-here-0");
}

pub(super) fn right_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).expect("the row is on screen");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
}

pub(super) fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).expect("the control is on screen");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
}

/// The point on a menu item carrying `label`, for menus whose item order is not the point.
pub(super) fn menu_label_point(rt: &Runtime<App>, label: &str) -> (f32, f32) {
    let rect = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("-menu"))
        .find(|e| e.text.as_deref() == Some(label))
        .map(|e| e.rect)
        .unwrap_or_else(|| panic!("no menu item labelled {label:?}"));
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

pub(super) fn click_menu_label(rt: &mut Runtime<App>, label: &str) {
    let (x, y) = menu_label_point(rt, label);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
}

pub(super) fn press(rt: &mut Runtime<App>, key: PhysicalKeyCode) {
    for pressed in [true, false] {
        rt.physical_input(PhysicalInput::Key {
            key,
            mods: Mods::default(),
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        });
        rt.frame(0.1);
    }
}

/// Sends the chord bound to `action` with `key` through the runtime, so the handler runs with
/// a live `Tx` — the paste's clipboard reads need one.
pub(super) fn action_key(rt: &mut Runtime<App>, action: Action, key: Key) {
    let event = event_for(&rt.state, action, key);
    rt.key(event);
}

/// Pastes by key and lets the clipboard reads land: the cut-marker read, then the files read,
/// each a frame later, then the scan the paste starts.
pub(super) fn paste_via_key(rt: &mut Runtime<App>) {
    action_key(rt, Action::Paste, Key::Command('v'));
    for _ in 0..10 {
        rt.frame(0.05);
    }
    rt.state.settle_scan();
    for _ in 0..4 {
        rt.frame(0.05);
    }
    rt.state.settle_scan();
}

pub(super) fn event_for(app: &App, action: Action, key: Key) -> KeyEvent {
    let chord = app.keybinds.chord(action).expect("the action is bound");
    KeyEvent {
        key,
        mods: chord.modifiers(),
    }
}

pub(super) fn scroll_offset(rt: &Runtime<App>) -> f32 {
    rt.state.list_scroll()
}

pub(super) fn scroll_settings_into_view(rt: &mut Runtime<App>, key: &str) {
    for _ in 0..10 {
        let panel = rt.presented("settings-scroll").expect("the page scrolls").0;
        let inside = rt.presented(key).is_some_and(|(rect, _)| {
            rect[1] >= panel[1] - 0.5 && rect[1] + rect[3] <= panel[1] + panel[3] + 0.5
        });
        if inside {
            return;
        }
        let (x, y) = rt.find("settings-scroll").expect("the page is on screen");
        rt.wheel_event(WheelEvent::new(0.0, -240.0).at(x, y));
        for _ in 0..8 {
            rt.frame(1.0 / 60.0);
        }
    }
    panic!("{key} never scrolled into view");
}

pub(super) fn command_bar_event(app: &App, shifted: bool) -> KeyEvent {
    let mut mods = app
        .keybinds
        .chord(Action::CommandBar)
        .expect("the command bar is bound")
        .modifiers();
    mods.shift |= shifted;
    KeyEvent {
        key: Key::Command('p'),
        mods,
    }
}

pub(super) fn click_with(rt: &mut Runtime<App>, key: &str, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
    click(rt, key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
}

pub(super) fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

pub(super) fn command() -> Mods {
    Mods {
        cmd: true,
        ..Mods::default()
    }
}

pub(super) fn control_shift() -> Mods {
    Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    }
}

pub(super) fn drag_box(rt: &mut Runtime<App>, to: &str, mods: Mods) {
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find(to).expect("the row is on screen");
    assert!(y1 < y, "the box starts below the rows");
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y1);
    rt.frame(0.05);
    rt.pointer_up(x, y1);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
}

pub(super) fn name_point(rt: &Runtime<App>, key: &str) -> (f32, f32) {
    // The name itself: the row's internal-drag handle. The picture at the row's start is the
    // drag-out handle, a different gesture with its own tests.
    let [x, y, _, h] = rt
        .presented(&format!("name-{key}"))
        .expect("the row's name is drawn")
        .0;
    (x + 4.0, y + h * 0.5)
}

pub(super) fn drag_row(rt: &mut Runtime<App>, from: &str, to: &str) {
    let (x0, y0) = name_point(rt, from);
    let (x1, y1) = rt.find(to).expect("the second row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
}

pub(super) fn write_places(path: &std::path::Path, rows: &[(String, String)], extra: &str) {
    let mut text = String::from(extra);
    text.push_str("favourites {\n");
    for (id, folder) in rows {
        text.push_str(&format!(
            "    place {} name={} path={}\n",
            crate::rules::quote(id),
            crate::rules::quote(folder.rsplit('/').next().unwrap_or(folder)),
            crate::rules::quote(folder),
        ));
    }
    text.push_str("}\n");
    fs::write(path, text).unwrap();
}
