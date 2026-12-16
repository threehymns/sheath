use super::helpers::*;
use crate::rules::Kind;
use std::fs;

#[test]
fn dragging_a_rule_rewrites_the_file_order() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (x, y) = rt
        .find("rule-first-0")
        .expect("the first rule is on screen");
    let (_, below) = rt
        .find("rule-second-0")
        .expect("the second rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y + 60.0);
    for _ in 0..10 {
        rt.frame(0.05);
    }

    let (_, lifted) = rt
        .find("rule-first-0")
        .expect("the dragged row is on screen");
    assert!(
        lifted > y + 40.0,
        "the row in hand follows the pointer: {lifted} from {y}"
    );
    let (_, stepped) = rt
        .find("rule-second-0")
        .expect("the row below is on screen");
    assert!(
        stepped < below - 20.0,
        "the row it passes steps up into the gap it left: {stepped} from {below}"
    );
    let midway = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let first = midway.find("first").expect("the first rule is still there");
    let second = midway
        .find("second")
        .expect("the second rule is still there");
    assert!(
        first < second,
        "nothing is written until the pointer is released: {midway}"
    );
    assert!(
        rt.state.rule_edit.is_none(),
        "the drag did not open the editor"
    );

    rt.pointer_up(x, y + 60.0);
    rt.frame(0.02);

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let first = text.find("first").expect("the first rule is still there");
    let second = text.find("second").expect("the second rule is still there");
    assert!(
        second < first,
        "the dragged rule moved above the other: {text}"
    );
    assert!(
        rt.find("rule-first-0").is_some() && rt.find("rule-second-0").is_some(),
        "the rows keep their keys, so the drop lands where the drag showed it"
    );
    assert_eq!(rt.state.rule_drag.dragging(), None, "the gesture is over");
}

#[test]
fn dragging_a_rule_at_the_settings_edge_scrolls_and_carries_its_slot() {
    let dir = fixture();
    let mut config = String::new();
    for i in 0..30 {
        config.push_str(&format!(
            "folder-rule \"r{i:02}\" {{\n    match path=\"/p{i:02}\"\n    layout list\n}}\n"
        ));
    }
    fs::write(dir.path().join("config.kdl"), config).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let [_, top, _, height] = rt.presented("settings-scroll").expect("the page scrolls").0;
    let bottom = top + height;
    let (x, y, slot) = (0..30)
        .filter_map(|i| {
            let key = format!("rule-r{i:02}-0");
            let [x, y, _, h] = rt.presented(&key)?.0;
            let center = y + h * 0.5;
            (center > top && center < bottom).then_some((x + 30.0, center, i))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a rule near the bottom edge is on screen");
    let scroll_before = rt
        .scroll_offset_f64("settings-scroll")
        .expect("the settings page scrolls")
        .1;
    let pointer_y = bottom - 2.0;

    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, pointer_y);
    rt.frame(0.05);
    for _ in 0..16 {
        rt.frame(1.0 / 60.0);
    }

    let scroll_after = rt
        .scroll_offset_f64("settings-scroll")
        .expect("the settings page scrolls")
        .1;
    let scrolled = scroll_after - scroll_before;
    assert!(
        scrolled > 40.0,
        "Rune's pointer-drag auto-scroll scrolled the settings page: {scroll_before} -> {scroll_after}"
    );
    assert!(
        rt.state.rule_drag.dragging().is_some(),
        "the rule drag is active at the edge"
    );
    let travel = pointer_y - y;
    let scrolled = scrolled as f32;
    let preview = rt.state.rule_drag.shift(Kind::Folder, slot);
    assert!(
        preview > travel + scrolled - 30.0,
        "the row preview adds the page's scroll displacement to the pointer travel: \
         preview {preview}, pointer travel {travel}, scroll {scrolled}"
    );
    let dragged = format!("rule-r{slot:02}-0");
    let (row, _) = rt.presented(&dragged).expect("the dragged row is drawn");
    let center = row[1] + row[3] * 0.5;
    assert!(
        (center - pointer_y).abs() < 30.0,
        "the row in hand stays under the pointer as the page scrolls: {center} vs {pointer_y}"
    );

    rt.pointer_up(x, pointer_y);
    rt.frame(0.1);

    let name = format!("r{slot:02}");
    let landed = rt
        .state
        .rules
        .rules
        .iter()
        .position(|rule| rule.name.as_deref() == Some(name.as_str()))
        .expect("the dragged rule is still there");
    assert!(
        landed >= slot + 2,
        "the drop lands at the slot the scrolled page showed: {slot} -> {landed} \
         after {scrolled} points scrolled"
    );
}

#[test]
fn a_small_move_at_the_edge_does_not_start_a_rule_drag() {
    let dir = fixture();
    let mut config = String::new();
    for i in 0..30 {
        config.push_str(&format!(
            "folder-rule \"r{i:02}\" {{\n    match path=\"/p{i:02}\"\n    layout list\n}}\n"
        ));
    }
    fs::write(dir.path().join("config.kdl"), config).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let [_, top, _, height] = rt.presented("settings-scroll").expect("the page scrolls").0;
    let bottom = top + height;
    let (x, y) = (0..30)
        .filter_map(|i| {
            let [rx, ry, _, rh] = rt.presented(&format!("rule-r{i:02}-0"))?.0;
            let y = (bottom - 2.0).min(ry + rh - 2.0).max(ry + 2.0);
            (y > bottom - 48.0 && y < bottom && ry < bottom && ry + rh > top)
                .then_some((rx + 30.0, y))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a rule row reaches the bottom edge zone");
    let original = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let scroll_before = rt
        .scroll_offset_f64("settings-scroll")
        .expect("the settings page scrolls")
        .1;

    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y + 1.0);
    rt.frame(0.05);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    let scroll_after = rt
        .scroll_offset_f64("settings-scroll")
        .expect("the settings page scrolls")
        .1;
    assert!(
        scroll_after > scroll_before,
        "Rune's edge auto-scroll moved the page under the small pointer move: \
         {scroll_before} -> {scroll_after}"
    );
    assert_eq!(
        rt.state.rule_drag.dragging(),
        None,
        "a one-point move at the edge does not start a rule drag"
    );
    rt.pointer_up(x, y + 1.0);
    rt.frame(0.1);
    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "the rule order is unchanged"
    );
    assert!(
        rt.state.rule_edit.is_some(),
        "the small move still reads as a click on the rule"
    );
}

#[test]
fn a_press_without_movement_leaves_the_order_alone() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (x, y) = rt
        .find("rule-first-0")
        .expect("the first rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_up(x, y);
    rt.frame(0.02);

    assert_eq!(
        rt.state.rule_drag.dragging(),
        None,
        "a press is not a drag until the pointer moves"
    );
    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let first = text.find("first").expect("the first rule is still there");
    let second = text.find("second").expect("the second rule is still there");
    assert!(first < second, "a click does not reorder: {text}");
}

#[test]
fn a_cancelled_rule_drag_puts_the_row_back() {
    let mut drag = crate::app::RuleDrag::default();
    drag.follow(Kind::Folder, 0, 2, 60.0, 60.0, 57.0);
    assert_eq!(drag.dragging(), Some((Kind::Folder, 0)));
    assert_eq!(
        drag.shift(Kind::Folder, 0),
        60.0,
        "the row in hand follows the pointer"
    );
    assert_eq!(
        drag.shift(Kind::Folder, 1),
        -57.0,
        "the next row opens the gap"
    );
    assert_eq!(
        drag.shift(Kind::Entry, 0),
        0.0,
        "the other section's first row is not the one in hand"
    );
    assert_eq!(
        drag.end(true),
        None,
        "Escape, or the window losing focus, moves nothing"
    );
    assert_eq!(drag.shift(Kind::Folder, 0), 0.0, "and every row goes back");
    assert_eq!(drag.shift(Kind::Folder, 1), 0.0);
}

#[test]
fn a_rule_drag_travel_adds_the_pages_scroll_displacement() {
    let mut drag = crate::app::RuleDrag::default();
    drag.press(120.0);
    assert_eq!(
        drag.travel(10.0, 120.0),
        10.0,
        "a page that did not move keeps the pointer travel"
    );
    assert_eq!(
        drag.travel(10.0, 180.0),
        70.0,
        "scrolling down carries the pointer over later content"
    );
    assert_eq!(
        drag.travel(10.0, 60.0),
        -50.0,
        "scrolling up carries it over earlier content"
    );
    let mut idle = crate::app::RuleDrag::default();
    idle.press(120.0);
    idle.follow(Kind::Folder, 0, 10, 1.0, idle.travel(1.0, 200.0), 57.0);
    assert_eq!(
        idle.dragging(),
        None,
        "page scrolling alone does not start a rule drag"
    );
    drag.follow(Kind::Folder, 2, 10, 40.0, drag.travel(40.0, 200.0), 57.0);
    assert_eq!(
        drag.shift(Kind::Folder, 2),
        120.0,
        "the row in hand follows the content travel"
    );
    assert_eq!(
        drag.shift(Kind::Folder, 4),
        -57.0,
        "the slot it passed opens above it"
    );
    assert_eq!(drag.end(false), Some((2, 4)));
}

#[test]
fn a_drag_does_not_start_while_the_editor_holds_changes() {
    let dir = fixture();
    let original = "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
                    folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n";
    fs::write(dir.path().join("config.kdl"), original).unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");
    click(&mut rt, "rule-first-0");
    rt.state
        .rule_fields_mut()
        .get_mut("m0.path")
        .expect("the matcher's path field")
        .text = "/typed".to_owned();
    rt.state.apply_rule_fields();
    rt.frame(0.05);

    let (x, y) = rt
        .find("rule-second-0")
        .expect("the second rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y + 60.0);
    rt.frame(0.05);

    assert_eq!(
        rt.state.rule_edit.as_ref().map(|edit| edit.index),
        Some(0),
        "the form stays open, so its changes are not lost to a drag"
    );
    assert_eq!(
        rt.state.rule_drag.dragging(),
        None,
        "the drag did not start"
    );

    rt.pointer_up(x, y + 60.0);
    rt.frame(0.05);
    assert!(
        rt.state.rule_edit.is_some(),
        "the release does not read as a click on the row and close the form"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
        original,
        "the file is untouched"
    );
}

#[test]
fn a_drag_closes_a_clean_editor_before_reordering() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");
    click(&mut rt, "rule-first-0");
    assert!(rt.state.rule_edit.is_some(), "the form is open");

    let (x, y) = rt
        .find("rule-second-0")
        .expect("the second rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y - 60.0);
    rt.frame(0.05);
    assert!(
        rt.state.rule_edit.is_none(),
        "the clean form closes so every row is the same height"
    );
    rt.pointer_up(x, y - 60.0);
    rt.frame(0.05);

    let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    let first = text.find("first").expect("the first rule is still there");
    let second = text.find("second").expect("the second rule is still there");
    assert!(second < first, "the drag reordered the rules: {text}");
}

#[test]
fn a_dragged_rule_is_drawn_whole_above_the_card_it_came_from() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (x, y) = rt
        .find("rule-first-0")
        .expect("the first rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y - 32.0);
    for _ in 0..10 {
        rt.frame(0.05);
    }

    let (lifted, _) = rt
        .presented("rule-first-0")
        .expect("the row in hand is drawn");
    let (card, _) = rt
        .presented("settings-folder-rules-card")
        .expect("the card is drawn");
    assert!(
        lifted[1] < card[1],
        "the row in hand rides above the card: {lifted:?} from {card:?}"
    );
    let shown = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("rule-first-0"))
        .expect("the row in hand is drawn")
        .visible;
    assert!(
        (shown[1] - lifted[1]).abs() < 0.5 && (shown[3] - lifted[3]).abs() < 0.5,
        "and the card does not cut it: {shown:?} in {card:?}"
    );

    rt.pointer_up(x, y - 32.0);
    rt.frame(0.05);
}

#[test]
fn dragging_a_rule_leaves_the_other_sections_rows_still() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
         folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n\
         entry-rule \"logs\" {\n    match name=\"*.log\"\n    hidden #true\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");
    click(&mut rt, "settings-tab-rules");

    let (x, y) = rt
        .find("rule-first-0")
        .expect("the first rule is on screen");
    let (_, entry_before) = rt.find("rule-logs-0").expect("the entry rule is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.pointer_move(x, y + 60.0);
    for _ in 0..10 {
        rt.frame(0.05);
    }

    let (_, lifted) = rt
        .find("rule-first-0")
        .expect("the dragged row is on screen");
    assert!(
        lifted > y + 40.0,
        "the row in hand follows the pointer: {lifted} from {y}"
    );
    let (_, entry_after) = rt.find("rule-logs-0").expect("the entry rule is on screen");
    assert!(
        (entry_after - entry_before).abs() < 0.5,
        "the other section's first row stays put: {entry_after} from {entry_before}"
    );

    rt.pointer_up(x, y + 60.0);
    rt.frame(0.05);
}
