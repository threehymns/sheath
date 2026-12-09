//! The footer's completion: the names a typed prefix offers, the keys that take one, and the
//! text a folder's completion leaves for the next.

use super::support::{documents, markdown, request};
use crate::app::App;
use crate::app::pick::{Mode, Pick, Request};
use crate::tests::helpers::*;
use rune::accesskit::{Node, NodeId, Role, TreeUpdate};
use rune::{Key, KeyEvent, Mods, Runtime};
use std::fs;

fn type_text(rt: &mut Runtime<App>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
}

/// The accessibility node an element key wrote, the way a screen reader reads it.
fn ak<'a>(tree: &'a TreeUpdate, key: &str) -> &'a Node {
    tree.nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.author_id() == Some(key))
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

/// The id the tree gave the element an accessibility key wrote.
fn ak_id(tree: &TreeUpdate, key: &str) -> NodeId {
    tree.nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no accessibility node keyed {key:?}"))
}

/// The footer's field, the node that holds the keyboard while completion shows.
fn field_input(tree: &TreeUpdate) -> &Node {
    tree.nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.role() == Role::TextInput && node.label() == Some("Name or path"))
        .expect("the footer's field is a text input")
}

fn suggestions(rt: &Runtime<App>) -> Vec<String> {
    rt.state
        .pick
        .as_ref()
        .map(|pick| {
            pick.suggestions
                .iter()
                .map(|suggestion| suggestion.text.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn typing_a_prefix_offers_the_names_that_start_with_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt"],
        "the files that begin with what was typed"
    );
    assert!(
        rt.presented("pick-suggest-content").is_some(),
        "the names are on screen over the footer"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "file10.txt",
        "Tab takes the keyboard's name"
    );
    assert_eq!(rt.state.pick_answer(), [dir.path().join("file10.txt")]);
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "a file's name is the whole completion, so the panel closes"
    );
}

#[test]
fn a_plain_return_reaches_the_dialog_from_an_open_panel() {
    let dir = fixture();
    fs::create_dir(dir.path().join("alpha2")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    // Typing a folder's name offers the folder that only begins with it, and the keyboard is
    // on no row: Return is still the dialog's.
    type_text(&mut rt, "alpha");
    assert_eq!(suggestions(&rt), ["alpha2/"]);

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.cwd,
        dir.path().join("alpha"),
        "the panel did not swallow Return: the Open stepped into the folder the field names"
    );
}

#[test]
fn a_save_asks_the_replace_question_and_loses_the_panel_for_it() {
    let dir = fixture();
    fs::write(dir.path().join("report.md"), "old").unwrap();
    fs::write(dir.path().join("report.md.bak"), "older").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "report.md");
    assert_eq!(
        suggestions(&rt),
        ["report.md.bak"],
        "the panel is up over the footer"
    );
    assert!(
        rt.presented("pick-suggest-content").is_some(),
        "the panel floats while the name is being completed"
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    // The panel closes with a short fade, so let the frames run the transition out.
    for _ in 0..10 {
        rt.frame(0.1);
    }
    assert!(
        rt.state.pick.as_ref().is_some_and(
            |pick| pick.confirm.as_deref() == Some(dir.path().join("report.md").as_path())
        ),
        "the panel did not swallow Return: the Save asked its replace question"
    );
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the question took the panel away"
    );
    assert!(
        rt.presented("pick-suggest-0").is_none(),
        "no row of the panel is left where the question's line sits"
    );
    assert!(
        rt.presented("pick-confirm").is_some(),
        "the question's line sits where the panel floated"
    );
}

#[test]
fn a_folder_matched_by_case_still_sorts_before_a_file_matched_exactly() {
    let dir = fixture();
    fs::create_dir(dir.path().join("Beta")).unwrap();
    fs::write(dir.path().join("betamax.txt"), "x").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "beta");
    assert_eq!(
        suggestions(&rt),
        ["Beta/", "betamax.txt"],
        "a folder leads the list even when only case matched it"
    );
}

#[test]
fn an_exact_case_file_match_sorts_before_one_matched_ignoring_case() {
    let dir = fixture();
    fs::write(dir.path().join("deltamax.txt"), "x").unwrap();
    fs::write(dir.path().join("DeltaMay.txt"), "y").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "deltam");
    assert_eq!(
        suggestions(&rt),
        ["deltamax.txt", "DeltaMay.txt"],
        "names of one kind put the exact-case match first"
    );
}

#[test]
fn the_field_names_the_listbox_and_the_row_the_arrows_highlight() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    let tree = rt.accessibility_tree();
    assert_eq!(
        ak(&tree, "pick-suggest-content").role(),
        Role::ListBox,
        "the panel is the listbox the field completes into"
    );
    assert_eq!(
        ak(&tree, "pick-name").controls(),
        [ak_id(&tree, "pick-suggest-content")],
        "the field names the listbox it completes into"
    );
    assert!(
        field_input(&tree).active_descendant().is_none(),
        "no row is highlighted until the arrows choose one"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    assert_eq!(
        ak(&tree, "pick-suggest-0").role(),
        Role::ListBoxOption,
        "each row is an option of that list"
    );
    assert_eq!(
        field_input(&tree).active_descendant(),
        Some(ak_id(&tree, "pick-suggest-0")),
        "the field names the row the arrows highlight"
    );
}

#[test]
fn a_paste_asks_for_completions_like_a_typed_key() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.paste("fil");
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "fil",
        "the paste landed in the field"
    );
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt"],
        "the pasted text asked for the names that fit"
    );
    assert!(
        rt.presented("pick-suggest-content").is_some(),
        "and the panel shows them"
    );
}

#[test]
fn a_folder_completion_stays_open_for_the_names_inside_it() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("inner.txt"), "in").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "al");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "alpha/",
        "a folder's completion keeps the separator"
    );
    assert_eq!(
        suggestions(&rt),
        ["alpha/inner.txt"],
        "and the panel shows what the folder holds"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "alpha/inner.txt");
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("alpha").join("inner.txt")]
    );
}

#[test]
fn a_typed_path_prefix_is_kept_in_the_completion() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "./al");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "./alpha/",
        "the completion keeps the prefix that was typed, not the path it resolved to"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, dir.path().join("alpha"));
}

#[test]
fn an_open_filter_drops_its_files_but_a_save_keeps_every_one() {
    let dir = fixture();
    let mut open = app(&dir);
    open.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Open, false)
    }));
    let mut rt = runtime(open);
    rt.frame(0.0);
    type_text(&mut rt, "fil");
    assert!(
        suggestions(&rt).is_empty(),
        "an Open cannot answer a file its filter leaves out"
    );

    let mut save = app(&dir);
    save.pick = Some(Pick::new(&Request {
        filters: vec![markdown()],
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(save);
    rt.frame(0.0);
    type_text(&mut rt, "fil");
    assert_eq!(
        suggestions(&rt),
        ["file10.txt", "file2.txt"],
        "a Save may name a file the filter would not open"
    );
}

#[test]
fn a_folder_picker_completes_only_folders() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    assert!(
        suggestions(&rt).is_empty(),
        "a folder answer is no file, so no file is offered"
    );

    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, ".s");
    assert_eq!(
        suggestions(&rt),
        [".secret/"],
        "a typed dot reaches a hidden folder, as a shell's completion does"
    );

    // With no name typed after a separator, the Show Hidden Files setting decides what the
    // folder offers.
    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, "./");
    assert_eq!(suggestions(&rt), ["./alpha/"]);
    rt.state.show_hidden = true;
    rt.frame(0.1);
    assert_eq!(
        suggestions(&rt),
        ["./.secret/", "./alpha/"],
        "showing hidden rows puts the hidden folder in the list"
    );
}

#[test]
fn a_plain_return_answers_while_a_chosen_name_is_taken() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "fil",
        "Return does not fill in a name the keyboard has not chosen"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        "file10.txt",
        "Return takes the first name the arrow chose"
    );
}

#[test]
fn a_save_takes_an_exact_existing_name_over_the_filter_extension() {
    let dir = fixture();
    fs::write(dir.path().join("Makefile"), "all:\n").unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        filters: vec![documents()],
        ..request(Mode::Save, false)
    }));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "Makefile");
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("Makefile")],
        "the file that is there, not Makefile.pdf"
    );

    rt.state.pick_name().text = "report".into();
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("report.pdf")],
        "a new name still takes the filter's extension"
    );
}

#[test]
fn a_lone_dot_dot_and_tilde_complete_the_folder_they_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "..");
    assert_eq!(
        suggestions(&rt),
        ["../"],
        "the parent folder completes to the path whose contents follow"
    );

    rt.state.pick_name().text.clear();
    rt.frame(0.1);
    type_text(&mut rt, "~");
    assert_eq!(
        suggestions(&rt),
        ["~/"],
        "a lone tilde completes the home folder"
    );
}

#[test]
fn an_absolute_path_completes_from_its_own_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    let prefix = dir.path().to_string_lossy().into_owned();
    type_text(&mut rt, &format!("{prefix}/al"));
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.pick_name().text,
        format!("{prefix}/alpha/"),
        "the absolute prefix is kept"
    );
}

#[test]
fn escape_closes_the_panel_before_the_dialog() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(
        rt.state.pick.is_some(),
        "Escape closed the panel, not the dialog"
    );
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "the panel is gone"
    );
    assert_eq!(
        rt.state.pick_name().text,
        "fil",
        "and the text it was completing is still there"
    );
}

#[test]
fn a_pointer_press_takes_the_name_it_lands_on() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    let [x, y, w, h] = rt
        .presented("pick-suggest-content")
        .expect("the panel is on screen")
        .0;
    assert!(
        w > 0.0 && h > 0.0,
        "the panel draws real rows, not an empty surface: {w} x {h}"
    );
    let [rx, ry, rw, rh] = rt
        .presented("pick-suggest-0")
        .expect("the first row is on screen")
        .0;
    assert!(
        rx >= x && ry >= y && rx + rw <= x + w && rh > 0.0,
        "the row is drawn inside the panel it floats in"
    );
    // The host's own press sequence moves first, then presses and releases; a panel that
    // unmounts between down and up would lose the name.
    rt.click("pick-suggest-0");
    assert_eq!(rt.state.pick_name().text, "file10.txt");
    assert!(rt.state.pick_name().focused);
}

#[test]
fn choosing_a_name_gives_the_field_the_keyboard() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    // The panel's rows call this, and the field takes the keyboard back after a press.
    rt.state.choose_pick_suggestion(1);
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "file2.txt");
    assert!(
        rt.state.pick_name().focused,
        "the next letter belongs to the field, not the row that was pressed"
    );
    type_text(&mut rt, "x");
    assert_eq!(rt.state.pick_name().text, "file2.txtx");
}

#[test]
fn a_row_click_stops_completing_the_name_it_put_there() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    type_text(&mut rt, "fil");
    click(&mut rt, "f:notes.md");
    rt.frame(0.1);
    assert_eq!(rt.state.pick_name().text, "notes.md");
    assert!(
        !rt.state
            .pick
            .as_ref()
            .is_some_and(|pick| pick.suggestions_open()),
        "a name the rows put in the field opens no completion panel"
    );
}
